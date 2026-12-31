//! Which windows' pages hear Files' exit questions yet (follow-up 4 to Slice 12): a window
//! closed before its page listens would hold its close with nobody asking. Such a close
//! waits for the page and is asked as soon as it listens; closed again before that, the
//! window closes.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, PoisonError};

use tauri::Manager;
use tauri_specta::Event;

use crate::AppState;
use crate::commands::app::{ExitDuringRecording, QuitAsked};

/// Asks `question` in `window`'s page: now, once the page listens, or not at all when the
/// person closed it again before it ever listened; true while the close waits.
pub fn hold_to_ask(window: &tauri::Window, question: Waiting) -> bool {
    let state = window.state::<AppState>();
    match state.listening.close_step(window.label(), question.clone()) {
        CloseStep::AskNow => {
            ask(window.app_handle(), window.label(), &question);
            true
        }
        CloseStep::AskWhenListening => {
            tracing::info!(
                window = window.label(),
                "a close waits for its page to listen"
            );
            true
        }
        CloseStep::Close => false,
    }
}

/// Sends `question` to `label`'s page.
fn ask(app: &tauri::AppHandle, label: &str, question: &Waiting) {
    let sent = match question {
        Waiting::Quit(quit) => quit.clone().emit_to(app, label),
        Waiting::Recording(recording) => recording.clone().emit_to(app, label),
    };
    if let Err(e) = sent {
        tracing::warn!(error = %e, window = label, "the window wasn't asked before quitting");
    }
}

/// This window's page hears the exit questions now (it says so once its listeners are in
/// place): a close held before then is asked now.
#[tauri::command]
pub fn window_listening(window: tauri::Window, state: tauri::State<'_, AppState>) {
    if let Some(question) = state.listening.listens(window.label()) {
        ask(window.app_handle(), window.label(), &question);
    }
}

/// A question a closing window must ask before Files quits.
#[derive(Debug, Clone)]
pub enum Waiting {
    Quit(QuitAsked),
    Recording(ExitDuringRecording),
}

/// What a close that needs a question does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseStep {
    /// The page listens: ask it now, and hold the close for the answer.
    AskNow,
    /// The page doesn't listen yet: hold the close, and ask once it does.
    AskWhenListening,
    /// Closed again before the page ever listened: the window closes.
    Close,
}

#[derive(Default)]
struct Pages {
    listening: HashSet<String>,
    waiting: HashMap<String, Waiting>,
}

/// The windows whose pages listen for exit questions, and the questions waiting for one.
#[derive(Default)]
pub struct Listening(Mutex<Pages>);

impl Listening {
    /// A close of `label` needs `question`: what to do with it.
    pub fn close_step(&self, label: &str, question: Waiting) -> CloseStep {
        let mut pages = self.lock();
        if pages.listening.contains(label) {
            return CloseStep::AskNow;
        }
        // Closed again while the first close still waits: the person means it.
        if pages.waiting.remove(label).is_some() {
            return CloseStep::Close;
        }
        pages.waiting.insert(label.to_owned(), question);
        CloseStep::AskWhenListening
    }

    /// `label`'s page listens now: the question its close was waiting for, to ask now.
    pub fn listens(&self, label: &str) -> Option<Waiting> {
        let mut pages = self.lock();
        pages.listening.insert(label.to_owned());
        pages.waiting.remove(label)
    }

    /// `label`'s page starts loading (again): it listens only once it says so.
    pub fn page_started(&self, label: &str) {
        self.lock().listening.remove(label);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Pages> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `label` is gone.
    pub fn forget(&self, label: &str) {
        let mut pages = self.lock();
        pages.listening.remove(label);
        pages.waiting.remove(label);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quit() -> Waiting {
        Waiting::Quit(QuitAsked {
            jobs: 1,
            unsaved: false,
            programs: 0,
            ink: 0,
        })
    }

    #[test]
    fn a_close_before_the_page_listens_is_asked_once_it_listens() {
        let pages = Listening::default();
        assert_eq!(
            pages.close_step("viewer-1", quit()),
            CloseStep::AskWhenListening
        );
        let asked = pages.listens("viewer-1");
        assert!(
            matches!(&asked, Some(Waiting::Quit(q)) if q.jobs == 1),
            "{asked:?}"
        );
        // Asked once; from now on its closes ask at once.
        assert!(pages.listens("viewer-1").is_none());
        assert_eq!(pages.close_step("viewer-1", quit()), CloseStep::AskNow);
    }

    #[test]
    fn closed_again_before_its_page_ever_listens_a_window_closes() {
        let pages = Listening::default();
        assert_eq!(
            pages.close_step("editor", quit()),
            CloseStep::AskWhenListening
        );
        assert_eq!(pages.close_step("editor", quit()), CloseStep::Close);
        // Nothing waits for it any more.
        assert!(pages.listens("editor").is_none());
    }

    #[test]
    fn a_page_loading_again_listens_only_once_it_says_so() {
        let pages = Listening::default();
        assert!(pages.listens("main").is_none());
        assert_eq!(pages.close_step("main", quit()), CloseStep::AskNow);
        pages.page_started("main");
        assert_eq!(
            pages.close_step("main", quit()),
            CloseStep::AskWhenListening
        );
        pages.forget("main");
        assert_eq!(
            pages.close_step("main", quit()),
            CloseStep::AskWhenListening,
            "a new window under the label starts afresh"
        );
    }
}
