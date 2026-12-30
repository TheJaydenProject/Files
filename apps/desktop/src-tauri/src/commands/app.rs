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
/// unsaved changes or end a program running in a terminal: it asks first.
#[derive(Debug, Clone, serde::Serialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct QuitAsked {
    pub jobs: u32,
    /// The text editor holds unsaved changes.
    pub unsaved: bool,
    /// Terminals running a program now.
    pub programs: u32,
}

/// What quitting now would stop or lose.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Busy {
    pub jobs: usize,
    pub unsaved: bool,
    pub programs: usize,
}

/// What quitting Files now would stop or lose: running jobs, the editor's unsaved
/// changes, programs running in terminals.
pub fn busy(state: &AppState) -> Busy {
    Busy {
        jobs: state.running_jobs.list().len(),
        unsaved: state.editors.holds_window(),
        programs: state.terminals.programs_running(),
    }
}

/// Whether a close or an exit asks first (final review I8, A-I14): it `quits` Files
/// while something is `busy`, and nobody has said to quit anyway.
pub fn asks_before_quitting(quits: bool, busy: Busy, confirmed: bool) -> bool {
    quits && (busy.jobs > 0 || busy.unsaved || busy.programs > 0) && !confirmed
}

/// Tells `window` to ask whether to quit while `busy`.
pub fn ask_before_quitting(window: &tauri::Window, busy: Busy) {
    if let Err(e) = quit_question(busy).emit_to(window, window.label()) {
        tracing::warn!(error = %e, "the window wasn't asked before quitting");
    }
}

/// The question's event for `busy`.
pub fn quit_question(busy: Busy) -> QuitAsked {
    QuitAsked {
        jobs: u32::try_from(busy.jobs).unwrap_or(u32::MAX),
        unsaved: busy.unsaved,
        programs: u32::try_from(busy.programs).unwrap_or(u32::MAX),
    }
}

/// Quits Files (`app.exit`); with jobs still running, the window asks first.
#[tauri::command]
pub fn app_exit(window: tauri::Window, state: tauri::State<'_, AppState>) -> Result<(), IpcError> {
    // Not Exit Files from the tray: a tray exit asked for earlier, then cancelled, is gone.
    state.tray_exit.store(false, Ordering::SeqCst);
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

    fn jobs(jobs: usize) -> Busy {
        Busy {
            jobs,
            ..Busy::default()
        }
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
        });
        assert_eq!((asked.jobs, asked.unsaved, asked.programs), (1, true, 2));
    }
}
