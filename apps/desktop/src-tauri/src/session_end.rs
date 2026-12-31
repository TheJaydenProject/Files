//! A restart, shut-down or sign-out while Files would lose work (DESIGN 10): every
//! window is watched for Windows' session-end messages (files-win). While something would
//! be lost, Files holds the end with its reason and asks its quit question; whatever
//! happens next, the editor's unsaved text is kept as copies the next start offers.

use std::sync::atomic::Ordering;

use tauri::Manager;
use tauri_specta::Event;

use crate::commands::app::Busy;

/// What Files does when Windows asks whether the session may end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryAnswer {
    /// Holds the end with this reason (ignored by Windows when the end is forced).
    pub reason: Option<String>,
    /// Keeps copies of the editor's unsaved text now.
    pub keeps_copies: bool,
    /// Asks the quit question in the front window.
    pub asks: bool,
}

/// The answer to WM_QUERYENDSESSION while `busy`: `forced` ends can't wait, and the
/// question is asked once per end (`asked` already).
pub fn answer_query(busy: Busy, forced: bool, asked: bool) -> QueryAnswer {
    let reason = session_end_reason(busy);
    QueryAnswer {
        keeps_copies: busy.unsaved,
        asks: reason.is_some() && !forced && !asked,
        reason,
    }
}

/// What Windows shows beside Files on its "preventing restart" screen: what would be
/// lost, most precious first; None when nothing would.
pub fn session_end_reason(busy: Busy) -> Option<String> {
    let mut said = Vec::new();
    if busy.unsaved {
        said.push("Files' text editor has unsaved changes.".to_owned());
    }
    match busy.ink {
        0 => {}
        1 => said.push("A PDF has ink Files hasn't saved yet.".to_owned()),
        n => said.push(format!("{n} PDFs have ink Files hasn't saved yet.")),
    }
    match busy.programs {
        0 => {}
        1 => said.push("A program is still running in a Files terminal.".to_owned()),
        n => said.push(format!(
            "{n} programs are still running in Files terminals."
        )),
    }
    match busy.jobs {
        0 => {}
        1 => said.push("Files is still running a job.".to_owned()),
        n => said.push(format!("Files is still running {n} jobs.")),
    }
    (!said.is_empty()).then(|| said.join(" "))
}

/// Hears every Files window's session-end messages: one for the app, so the question is
/// asked once per end, whichever window Windows asks first.
pub struct SessionWatch {
    app: tauri::AppHandle,
    asked: std::sync::atomic::AtomicBool,
}

impl SessionWatch {
    pub fn new(app: tauri::AppHandle) -> SessionWatch {
        SessionWatch {
            app,
            asked: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// Keeps copies of the editor's unsaved text, as the editor last sent it.
    fn keep_copies(&self) {
        let state = self.app.state::<crate::AppState>();
        let texts = state.editors.unsaved_texts();
        if let Err(e) = state.recovery.keep(&texts) {
            tracing::warn!(error = %e, "the editor's unsaved text wasn't kept");
        }
    }
}

impl files_win::SessionEnd for SessionWatch {
    fn query(&self, forced: bool) -> Option<String> {
        let state = self.app.state::<crate::AppState>();
        let busy = crate::commands::app::busy(&state);
        let asked = self.asked.load(Ordering::SeqCst);
        let answer = answer_query(busy, forced, asked);
        if answer.keeps_copies {
            self.keep_copies();
        }
        if answer.asks {
            self.asked.store(true, Ordering::SeqCst);
            if let Some(window) = crate::window::asking_window(&self.app) {
                crate::window::bring_window_forward(&window);
                let question = crate::commands::app::quit_question(busy);
                if let Err(e) = question.emit_to(&self.app, window.label()) {
                    tracing::warn!(error = %e, "the session's end wasn't asked about");
                }
            }
        }
        if let Some(reason) = &answer.reason {
            tracing::info!(forced, reason = %reason, "Windows asked to end the session");
        }
        answer.reason
    }

    fn end(&self, ending: bool) {
        self.asked.store(false, Ordering::SeqCst);
        let state = self.app.state::<crate::AppState>();
        if !ending {
            // Called off: the person is back, with every tab still open.
            state.recovery.drop_round();
            return;
        }
        tracing::info!("the session is ending");
        // The text as the editor last sent it; none left unsaved takes the copies away.
        self.keep_copies();
    }
}

/// Watches `window` for the session's end; again for a window watched already does
/// nothing. Runs on the main thread, which made every window.
pub fn watch(window: &tauri::Window) {
    let app = window.app_handle().clone();
    let label = window.label().to_owned();
    let hwnd = match window.hwnd() {
        Ok(hwnd) => hwnd.0 as isize,
        Err(e) => {
            tracing::warn!(error = %e, window = %label, "a window isn't watched for the session's end");
            return;
        }
    };
    let on_main = app.clone();
    let result = on_main.run_on_main_thread(move || {
        let state = app.state::<crate::AppState>();
        let watch = state
            .session_watch
            .get_or_init(|| std::sync::Arc::new(SessionWatch::new(app.clone())))
            .clone();
        if let Err(e) = files_win::watch_session_end(hwnd, watch) {
            tracing::warn!(error = %e, window = %label, "a window isn't watched for the session's end");
        }
    });
    if let Err(e) = result {
        tracing::warn!(error = %e, "a window isn't watched for the session's end");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn busy(unsaved: bool, ink: usize, programs: usize, jobs: usize) -> Busy {
        Busy {
            jobs,
            unsaved,
            programs,
            ink,
        }
    }

    #[test]
    fn the_reason_says_what_would_be_lost() {
        assert_eq!(session_end_reason(Busy::default()), None);
        let said = |b: Busy| session_end_reason(b).unwrap();
        assert_eq!(
            said(busy(true, 0, 0, 0)),
            "Files' text editor has unsaved changes."
        );
        assert_eq!(
            said(busy(false, 1, 0, 0)),
            "A PDF has ink Files hasn't saved yet."
        );
        assert_eq!(
            said(busy(false, 2, 0, 0)),
            "2 PDFs have ink Files hasn't saved yet."
        );
        assert_eq!(
            said(busy(false, 0, 1, 0)),
            "A program is still running in a Files terminal."
        );
        assert_eq!(
            said(busy(false, 0, 3, 0)),
            "3 programs are still running in Files terminals."
        );
        assert_eq!(said(busy(false, 0, 0, 1)), "Files is still running a job.");
        assert_eq!(said(busy(false, 0, 0, 4)), "Files is still running 4 jobs.");
        assert_eq!(
            said(busy(true, 0, 0, 2)),
            "Files' text editor has unsaved changes. Files is still running 2 jobs."
        );
    }

    #[test]
    fn a_session_end_waits_and_asks_only_while_work_would_be_lost() {
        let nothing = answer_query(Busy::default(), false, false);
        assert_eq!(
            nothing,
            QueryAnswer {
                reason: None,
                keeps_copies: false,
                asks: false
            }
        );
        // Unsaved text: the end waits with the reason, copies are kept at once (Windows
        // may end Files without another word), and the quit question shows.
        let unsaved = answer_query(busy(true, 0, 0, 0), false, false);
        assert!(unsaved.reason.is_some() && unsaved.keeps_copies && unsaved.asks);
        // Asked already during this end: not again.
        assert!(!answer_query(busy(true, 0, 0, 0), false, true).asks);
        // A forced end can't wait for an answer: copies only.
        let forced = answer_query(busy(true, 0, 0, 0), true, false);
        assert!(forced.keeps_copies && !forced.asks);
        // A running job holds the end too, but there's no text to copy.
        let job = answer_query(busy(false, 0, 0, 1), false, false);
        assert!(job.reason.is_some() && job.asks && !job.keeps_copies);
    }
}
