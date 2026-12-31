//! Which windows' pages hear Files' exit questions yet (follow-up 4 to Slice 12): a window
//! closed before its page listens would hold its close with nobody asking. Such a close
//! waits for the page and runs again as soon as it listens, so its question says what is
//! busy then; closed again before that, the window closes.

use std::collections::HashSet;
use std::sync::{Mutex, PoisonError};

use tauri::Manager;
use tauri_specta::Event;

use crate::AppState;
use crate::commands::app::{ExitDuringRecording, QuitAsked};

/// Asks `question` in `window`'s page now, or holds the close until the page listens
/// (when the close runs again), or not at all when the person closed it again before it
/// ever listened; true while the close waits.
pub fn hold_to_ask(window: &tauri::Window, question: Waiting) -> bool {
    let state = window.state::<AppState>();
    match state.listening.close_step(window.label()) {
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
/// place): a close held before then runs again, and asks with what is busy now, or
/// closes the window when nothing is any more.
#[tauri::command]
pub fn window_listening(window: tauri::Window, state: tauri::State<'_, AppState>) {
    on_page_listening(&state.listening, window.label(), || {
        if let Err(e) = window.close() {
            tracing::warn!(error = %e, window = window.label(), "a held close didn't run again");
        }
    });
}

/// `label`'s page listens now: a close held for it runs again (`close`), once.
fn on_page_listening(listening: &Listening, label: &str, close: impl FnOnce()) {
    if listening.listens(label) == Listened::CloseAgain {
        close();
    }
}

/// This window's page stopped hearing the exit questions (it unmounted, or crashed into
/// its fallback): its closes wait for it to listen again, and a second close closes it
/// (review B-15).
#[tauri::command]
pub fn window_stopped_listening(window: tauri::Window, state: tauri::State<'_, AppState>) {
    state.listening.page_started(window.label());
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

/// What a page starting to listen means for its window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listened {
    Nothing,
    /// A close waited for the page: it runs again now.
    CloseAgain,
}

#[derive(Default)]
struct Pages {
    listening: HashSet<String>,
    /// Windows whose close waits for their page.
    waiting: HashSet<String>,
}

/// The windows whose pages listen for exit questions, and the closes waiting for one.
#[derive(Default)]
pub struct Listening(Mutex<Pages>);

impl Listening {
    /// A close of `label` needs a question: what to do with it.
    pub fn close_step(&self, label: &str) -> CloseStep {
        let mut pages = self.lock();
        if pages.listening.contains(label) {
            return CloseStep::AskNow;
        }
        // Closed again while the first close still waits: the person means it.
        if pages.waiting.remove(label) {
            return CloseStep::Close;
        }
        pages.waiting.insert(label.to_owned());
        CloseStep::AskWhenListening
    }

    /// `label`'s page listens now: whether a close was waiting for it.
    pub fn listens(&self, label: &str) -> Listened {
        let mut pages = self.lock();
        pages.listening.insert(label.to_owned());
        if pages.waiting.remove(label) {
            Listened::CloseAgain
        } else {
            Listened::Nothing
        }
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

    #[test]
    fn a_close_before_the_page_listens_runs_again_once_it_listens() {
        // Review A's busy-state point: the held close used to ask the first close's
        // question ("1 job running") after the job had finished. It now runs again, so
        // its question says what is busy when the page can ask.
        let pages = Listening::default();
        assert_eq!(pages.close_step("viewer-1"), CloseStep::AskWhenListening);
        assert_eq!(pages.listens("viewer-1"), Listened::CloseAgain);
        // Once; from now on its closes ask at once.
        assert_eq!(pages.listens("viewer-1"), Listened::Nothing);
        assert_eq!(pages.close_step("viewer-1"), CloseStep::AskNow);
    }

    #[test]
    fn a_page_listening_runs_its_held_close_again_once() {
        // Review W12: the test above stops at Listening; this goes through what
        // window_listening runs, up to the close itself.
        let pages = Listening::default();
        let closes = std::cell::Cell::new(0);
        on_page_listening(&pages, "main", || closes.set(closes.get() + 1));
        assert_eq!(closes.get(), 0, "no close was held");
        assert_eq!(pages.close_step("viewer-1"), CloseStep::AskWhenListening);
        on_page_listening(&pages, "viewer-1", || closes.set(closes.get() + 1));
        assert_eq!(closes.get(), 1, "the held close runs again");
        on_page_listening(&pages, "viewer-1", || closes.set(closes.get() + 1));
        assert_eq!(closes.get(), 1, "once");
    }

    #[test]
    fn closed_again_before_its_page_ever_listens_a_window_closes() {
        let pages = Listening::default();
        assert_eq!(pages.close_step("editor"), CloseStep::AskWhenListening);
        assert_eq!(pages.close_step("editor"), CloseStep::Close);
        // Nothing waits for it any more.
        assert_eq!(pages.listens("editor"), Listened::Nothing);
    }

    #[test]
    fn a_page_loading_again_listens_only_once_it_says_so() {
        let pages = Listening::default();
        assert_eq!(pages.listens("main"), Listened::Nothing);
        assert_eq!(pages.close_step("main"), CloseStep::AskNow);
        pages.page_started("main");
        assert_eq!(pages.close_step("main"), CloseStep::AskWhenListening);
        pages.forget("main");
        assert_eq!(
            pages.close_step("main"),
            CloseStep::AskWhenListening,
            "a new window under the label starts afresh"
        );
    }
}
