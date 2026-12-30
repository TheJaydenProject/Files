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

/// Sent to a window when quitting would stop jobs still running, lose an editor's
/// unsaved changes or a PDF's ink not saved yet, or end a program running in a terminal:
/// it asks first.
#[derive(Debug, Clone, serde::Serialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct QuitAsked {
    pub jobs: u32,
    /// The text editor holds unsaved changes.
    pub unsaved: bool,
    /// Terminals running a program now.
    pub programs: u32,
    /// PDF readers holding ink not saved yet.
    pub ink: u32,
}

/// What quitting now would stop or lose.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Busy {
    pub jobs: usize,
    pub unsaved: bool,
    pub programs: usize,
    pub ink: usize,
}

/// What quitting Files now would stop or lose: running jobs, the editor's unsaved
/// changes, programs running in terminals, PDF ink not saved yet.
pub fn busy(state: &AppState) -> Busy {
    Busy {
        jobs: state.running_jobs.list().len(),
        unsaved: state.editors.holds_window(),
        programs: state.terminals.programs_running(),
        ink: state.reader_ink.count(),
    }
}

/// Whether a close or an exit asks first (final review I8, A-I14): it `quits` Files
/// while something is `busy`, and nobody has said to quit anyway.
pub fn asks_before_quitting(quits: bool, busy: Busy, confirmed: bool) -> bool {
    quits && (busy.jobs > 0 || busy.unsaved || busy.programs > 0 || busy.ink > 0) && !confirmed
}

/// Tells `window` to ask whether to quit while `busy`.
pub fn ask_before_quitting(window: &tauri::Window, busy: Busy) {
    if let Err(e) = quit_question(busy).emit_to(window, window.label()) {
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
/// (paused or not), which would end the helper and cut the recording short. A helper
/// that isn't `connected` took its recording with it, so nothing is asked (B-I1).
pub fn asks_for_recording(
    quits: bool,
    recording: files_capture::RecordingState,
    connected: bool,
) -> bool {
    quits && recording.running && connected
}

/// Whether closing a window asks first because of a recording: it `is_last`, so Files
/// ends, the helper ends with it (`helper_exits`), and `recording_asks` (B-C1).
pub fn closing_asks(is_last: bool, helper_exits: bool, recording_asks: bool) -> bool {
    is_last && helper_exits && recording_asks
}

/// The one window that shows exit.ask (B-6): the one whose Exit `asking`, else the one
/// `chosen` once (`crate::window::asking_window`, review H3).
pub fn exit_ask_window(asking: Option<&str>, chosen: Option<String>) -> Option<String> {
    asking.map(str::to_owned).or(chosen)
}

/// Whether a helper is connected now.
fn helper_connected(state: &AppState) -> bool {
    state
        .helper
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        .is_some_and(files_capture::Supervisor::is_connected)
}

/// Whether a recording runs now, as far as main can tell: the helper said so and is
/// still connected.
pub fn recording_runs(state: &AppState) -> bool {
    let recording = *state
        .recording
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    asks_for_recording(true, recording, helper_connected(state))
}

/// Asks before an exit during a recording, in the window `asking` (else the front one);
/// true when it asked (the exit waits for the answer: "Stop it and exit", or Cancel).
pub fn ask_if_recording(app: &tauri::AppHandle, state: &AppState, asking: Option<&str>) -> bool {
    if !recording_runs(state) {
        return false;
    }
    let paused = state
        .recording
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .paused;
    // Chosen once: the window brought forward is the one asked (review H3).
    let chosen = asking
        .is_none()
        .then(|| crate::window::asking_window(app))
        .flatten();
    if let Some(window) = &chosen {
        crate::window::bring_window_forward(window);
    }
    let Some(label) = exit_ask_window(asking, chosen.map(|w| w.label().to_owned())) else {
        return false;
    };
    if let Err(e) = (ExitDuringRecording { paused }).emit_to(app, label.as_str()) {
        tracing::warn!(error = %e, "the window wasn't asked before exiting");
    }
    true
}

/// How waiting for a recording to stop ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    Stopped,
    /// Cancel or Esc while it stopped: the recording still stops, and Files stays.
    Cancelled,
}

/// Waits until `has_stopped` or `is_cancelled` says so, looking every `every`, for at
/// most `longest`.
pub fn wait_for_stop(
    has_stopped: &dyn Fn() -> bool,
    is_cancelled: &dyn Fn() -> bool,
    longest: Duration,
    every: Duration,
) -> Result<Stop, IpcError> {
    let until = Instant::now() + longest;
    loop {
        if has_stopped() {
            return Ok(Stop::Stopped);
        }
        if is_cancelled() {
            return Ok(Stop::Cancelled);
        }
        if Instant::now() >= until {
            return Err(IpcError::new(
                ErrorCode::Busy,
                "The recording didn't stop in time, so Files stayed open to keep it.",
            ));
        }
        std::thread::sleep(every);
    }
}

/// How long "Stop it and exit" waits for the recording to be finished and kept.
const RECORDING_STOP_WAIT: Duration = Duration::from_secs(15);

/// "Stop it and exit" (exit.ask): the recording stops and is kept, then Files quits as
/// Exit does (running jobs still ask). Cancel while it stops keeps Files open. A refusal
/// is the dialog's second face: "Files did not exit" and why.
#[tauri::command(async)]
pub fn app_stop_recording_and_exit(
    app: tauri::AppHandle,
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
) -> Result<(), IpcError> {
    state.exit_cancelled.store(false, Ordering::SeqCst);
    let stopped = {
        let helper = state
            .helper
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match helper.as_ref() {
            Some(helper) if helper.is_connected() => Some(helper.stop_recording()),
            // No helper connected records nothing (B-I1): Files just exits.
            _ => None,
        }
    };
    if let Some(stopped) = stopped {
        stopped.map_err(|e| IpcError::new(ErrorCode::Internal, e.to_string()))?;
        let waited = wait_for_stop(
            &|| {
                !state
                    .recording
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .running
            },
            &|| state.exit_cancelled.load(Ordering::SeqCst),
            RECORDING_STOP_WAIT,
            Duration::from_millis(100),
        )?;
        if waited == Stop::Cancelled {
            return Ok(());
        }
    }
    // Jobs or unsaved work still ask, in the window that showed exit.ask (review H3).
    crate::commands::instance::quit_from(&app, Some(window.label()));
    Ok(())
}

/// Cancel or Esc in exit.ask while the recording stops: the recording is still finished
/// and kept, but Files stays open (B-6).
#[tauri::command]
pub fn app_cancel_exit(state: tauri::State<'_, AppState>) {
    state.exit_cancelled.store(true, Ordering::SeqCst);
}

/// The question's event for `busy`.
pub fn quit_question(busy: Busy) -> QuitAsked {
    QuitAsked {
        jobs: u32::try_from(busy.jobs).unwrap_or(u32::MAX),
        unsaved: busy.unsaved,
        programs: u32::try_from(busy.programs).unwrap_or(u32::MAX),
        ink: u32::try_from(busy.ink).unwrap_or(u32::MAX),
    }
}

/// Quits Files (`app.exit`). A running recording asks first, since "Stop it and exit"
/// only stops it and keeps it, then comes back here; then running jobs, an editor's
/// unsaved changes and a terminal's running program ask, whose Quit anyway ends Files.
/// Cancel at either step leaves nothing lost and no answer standing.
#[tauri::command]
pub fn app_exit(window: tauri::Window, state: tauri::State<'_, AppState>) -> Result<(), IpcError> {
    // Not Exit Files from the tray: a tray exit asked for earlier, then cancelled, is gone.
    crate::commands::tray::begin_quit(&state.tray_exit, false);
    if ask_if_recording(window.app_handle(), &state, Some(window.label())) {
        return Ok(());
    }
    let busy = busy(&state);
    if asks_before_quitting(true, busy, state.quit_anyway.load(Ordering::SeqCst)) {
        ask_before_quitting(&window, busy);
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
/// (for at most PUT_BACK_WAIT); the other jobs stop where they are. The PDF readers then
/// save their ink (for at most INK_SAVE_WAIT, review H1).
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
    crate::commands::readers::save_ink_before_quitting(&app);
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

    fn jobs(jobs: usize) -> Busy {
        Busy {
            jobs,
            ..Busy::default()
        }
    }

    #[test]
    fn exit_during_recording_asks() {
        let running = files_capture::RecordingState {
            running: true,
            paused: false,
        };
        assert!(asks_for_recording(true, running, true));
        let paused = files_capture::RecordingState {
            running: true,
            paused: true,
        };
        assert!(asks_for_recording(true, paused, true), "paused still runs");
        assert!(!asks_for_recording(
            true,
            files_capture::RecordingState::default(),
            true
        ));
        assert!(
            !asks_for_recording(false, running, true),
            "another window stays open"
        );
        // A helper that died took its recording with it: nothing to ask about (B-I1).
        assert!(!asks_for_recording(true, running, false));
    }

    #[test]
    fn closing_the_last_window_asks_when_the_helper_would_go_with_it() {
        // The last window closing ends Files, and the helper with it unless it stays
        // resident: a recording would be cut short (B-C1).
        assert!(closing_asks(true, true, true));
        assert!(!closing_asks(false, true, true), "another window stays");
        assert!(
            !closing_asks(true, false, true),
            "the helper stays and records on"
        );
        assert!(!closing_asks(true, true, false), "nothing records");
    }

    #[test]
    fn exit_ask_goes_to_the_window_that_asked() {
        // Only one window shows the question (B-6): the one whose Exit asked, else the
        // front one.
        assert_eq!(
            exit_ask_window(Some("window-2"), Some("main".into())),
            Some("window-2".into())
        );
        assert_eq!(
            exit_ask_window(None, Some("main".into())),
            Some("main".into())
        );
        assert_eq!(exit_ask_window(None, None), None);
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
            &|| false,
            Duration::from_secs(5),
            Duration::from_millis(1),
        );
        assert_eq!(ended.unwrap(), Stop::Stopped);
        // Cancel or Esc while it stops: the recording still stops, Files stays (B-6).
        let cancelled = wait_for_stop(
            &|| false,
            &|| true,
            Duration::from_secs(5),
            Duration::from_millis(1),
        );
        assert_eq!(cancelled.unwrap(), Stop::Cancelled);
        // Never ends: Files says so and stays.
        let stuck = wait_for_stop(
            &|| false,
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
        assert!(asks_before_quitting(true, jobs(2), false));
        assert!(
            !asks_before_quitting(true, jobs(2), true),
            "told to quit anyway"
        );
        assert!(
            !asks_before_quitting(true, jobs(0), false),
            "nothing running"
        );
        assert!(
            !asks_before_quitting(false, jobs(2), false),
            "another window stays open"
        );
    }

    #[test]
    fn quitting_asks_with_unsaved_text_or_a_program_in_a_terminal() {
        let unsaved = Busy {
            unsaved: true,
            ..Busy::default()
        };
        let program = Busy {
            programs: 1,
            ..Busy::default()
        };
        assert!(
            asks_before_quitting(true, unsaved, false),
            "the editor's unsaved text"
        );
        assert!(
            asks_before_quitting(true, program, false),
            "a program in a terminal"
        );
        assert!(
            !asks_before_quitting(true, unsaved, true),
            "told to quit anyway"
        );
        let asked = quit_question(Busy {
            jobs: 1,
            unsaved: true,
            programs: 2,
            ink: 0,
        });
        assert_eq!((asked.jobs, asked.unsaved, asked.programs), (1, true, 2));
    }

    #[test]
    fn quitting_asks_while_a_pdf_holds_ink_not_saved_yet() {
        // Review H1: a save refused, or strokes drawn in the last moment.
        let ink = Busy {
            ink: 2,
            ..Busy::default()
        };
        assert!(asks_before_quitting(true, ink, false));
        assert!(
            !asks_before_quitting(true, ink, true),
            "Quit anyway saves what it can first"
        );
        assert_eq!(quit_question(ink).ink, 2);
    }
}
