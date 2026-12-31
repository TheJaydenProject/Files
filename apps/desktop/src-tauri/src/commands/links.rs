//! `files-app://` links in the app (DESIGN §7.5, B-11): what one does in the window in
//! front, and the Settings › Windows switch that registers them.

use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};

use files_core::IpcError;
use files_shell::{AppLink, RegRoot};
use serde::{Deserialize, Serialize};
use tauri::{EventTarget, Manager};
use tauri_specta::Event;

use crate::AppState;

/// The scheme "Register Files links" registers.
pub const SCHEME: &str = "files-app";
pub const UNKNOWN_LINK: &str = "Files didn't open that link: it isn't one Files knows.";

/// What a `files-app://` link asks of the window in front.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum LinkAnswer {
    /// Run this command, as the palette would; `--run` (B-37) may pass JSON arguments.
    Command { id: String, args: Option<String> },
    /// Say this.
    Notice { message: String },
    /// Open Connect… at Link with this PC's id typed (empty: none), to open or not.
    ConnectLink { id: String },
    /// `--open-tab` and `--select` (B-37): `folder` in a new tab of the active pane, the
    /// cursor on `name` when given.
    OpenTab {
        folder: String,
        name: Option<String>,
    },
}

/// A link is waiting for the window in front, which takes it with `link_pending`. A window
/// that wasn't loaded yet takes it as it starts.
#[derive(Debug, Clone, Serialize, specta::Type, tauri_specta::Event)]
pub struct LinkWaiting;

/// What `uri` does. A link can come from any web page (B-11): those that would let
/// another PC in run commands that ask inside Files first (`link.serve-on`, Connect… for
/// `link-add`); those that stop something act at once.
pub fn link_answer(uri: &str) -> LinkAnswer {
    let command = |id: &str| LinkAnswer::Command {
        id: id.to_owned(),
        args: None,
    };
    match files_shell::parse_files_app(uri) {
        Ok(AppLink::Settings) => command("settings.open"),
        Ok(AppLink::LinkServeOn) => command("link.serve-on"),
        Ok(AppLink::LinkServeOff) => command("link.serve-off"),
        Ok(AppLink::LinkDisconnect) => command("link.disconnect"),
        Ok(AppLink::LinkAdd) => LinkAnswer::ConnectLink { id: String::new() },
        Err(_) => LinkAnswer::Notice {
            message: UNKNOWN_LINK.to_owned(),
        },
    }
}

/// A launch handed Files `--uri <uri>`: Files comes forward and the window in front
/// does what the link says.
pub fn open_link(app: &tauri::AppHandle, uri: &str) {
    hand_to_front(app, link_answer(uri));
}

/// What waits for the window in front, in the order it came (13A fix X13).
#[derive(Default)]
pub struct PendingLinks(Mutex<VecDeque<LinkAnswer>>);

/// How many links may wait for the window in front: a script launching `files --run`
/// faster than a window takes them is refused past this, its launch exiting with 1 (13A
/// second round, Y8). The page keeps as many (WAITING_MAX in active-frame.ts).
pub const PENDING_MAX: usize = 32;

impl PendingLinks {
    /// Queues `answer`; false, leaving it out, when PENDING_MAX already wait.
    pub fn push(&self, answer: LinkAnswer) -> bool {
        let mut waiting = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if waiting.len() >= PENDING_MAX {
            return false;
        }
        waiting.push_back(answer);
        true
    }

    /// Whether one more may wait.
    pub fn has_room(&self) -> bool {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).len() < PENDING_MAX
    }

    /// Everything waiting, oldest first; taking it leaves none.
    pub fn take_all(&self) -> Vec<LinkAnswer> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
            .collect()
    }
}

/// Files comes forward, and the window in front does `answer`: a link's, or a tray
/// choice that needs a window ("Add a remote PC…", "Link settings…").
pub fn hand_to_front(app: &tauri::AppHandle, answer: LinkAnswer) {
    // A launch is refused before it gets here (instance::admits); anything else past the
    // limit is let go, and the window still comes forward to take what waits.
    if !app.state::<AppState>().pending_link.push(answer) {
        tracing::warn!("a link was left out: {PENDING_MAX} already wait for a window");
    }
    crate::window::bring_forward(app);
    if let Some(window) = crate::window::front_window(app)
        && let Err(e) = LinkWaiting.emit_to(app, EventTarget::webview_window(window.label()))
    {
        tracing::warn!(error = %e, "the window in front wasn't told of a link");
    }
}

/// What waits for this window, oldest first: two launches close together each run, in
/// the order they came (13A fix X13). Taking it leaves none.
#[tauri::command]
pub fn link_pending(state: tauri::State<'_, AppState>) -> Vec<LinkAnswer> {
    state.pending_link.take_all()
}

/// The links "Register Files links" registers: `files-app://`, `files.viewer:`,
/// `files.text:`, `files.book:` and `files.link:` (DESIGN §7.5, B-11).
pub const LINK_SCHEMES: [&str; 5] = [
    SCHEME,
    crate::cli::VIEWER_SCHEME,
    crate::cli::TEXT_SCHEME,
    crate::cli::BOOK_SCHEME,
    crate::cli::LINK_SCHEME,
];

/// Whether Files' links open Files now: all of them, so the switch shows off when one
/// is missing (final review A-M10).
#[tauri::command(async)]
pub fn links_registered() -> bool {
    let root = RegRoot::user();
    LINK_SCHEMES
        .iter()
        .all(|scheme| files_shell::scheme_is_ours(&root, scheme))
}

/// The links to register again at start: when `files-app://` opens this very Files (its
/// switch was turned on with it), each other link of Files' that doesn't, such as
/// `files.text:`, `files.book:` and `files.link:`, which came in later versions (final
/// review A-M10).
pub fn links_to_repair(opens_this_files: impl Fn(&str) -> bool) -> Vec<&'static str> {
    if !opens_this_files(SCHEME) {
        return Vec::new();
    }
    LINK_SCHEMES[1..]
        .iter()
        .copied()
        .filter(|scheme| !opens_this_files(scheme))
        .collect()
}

/// At start: links this very Files switched on get the ones added since. Another copy
/// of Files (a build elsewhere) changes nothing.
pub fn repair_links() {
    let root = RegRoot::user();
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    for scheme in links_to_repair(|scheme| files_shell::scheme_opens(&root, scheme, &exe)) {
        if let Err(e) = files_shell::register_scheme(&root, scheme, &exe) {
            tracing::warn!(scheme, error = %e, "a Files link couldn't be registered again");
        }
    }
}

/// "Register Files links": registers Files' links for this Files, or removes them while
/// they're Files' own. Another app's scheme changes nothing.
#[tauri::command(async)]
pub fn links_register(on: bool) -> Result<bool, IpcError> {
    register_links(&RegRoot::user(), on, &std::env::current_exe()?)?;
    Ok(links_registered())
}

/// Registers each of Files' links under `root` to open `files_exe`, or removes them.
fn register_links(root: &RegRoot, on: bool, files_exe: &std::path::Path) -> Result<(), IpcError> {
    for scheme in LINK_SCHEMES {
        if on {
            files_shell::register_scheme(root, scheme, files_exe)
                .map_err(crate::commands::explorer::takeover_error)?;
        } else {
            files_shell::unregister_scheme(root, scheme)
                .map_err(crate::commands::explorer::takeover_error)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(message: &str) -> LinkAnswer {
        LinkAnswer::Notice {
            message: message.to_owned(),
        }
    }

    #[test]
    fn two_launches_close_together_each_run_in_order() {
        // 13A fix X13 (review A-I5): `files --run a` then `files --run b` before the
        // window takes either: both wait, and the window takes a then b.
        let pending = PendingLinks::default();
        let run = |id: &str| LinkAnswer::Command {
            id: id.to_owned(),
            args: None,
        };
        pending.push(run("frame.view.tiles"));
        pending.push(run("frame.view.details"));
        pending.push(notice("hi"));
        assert_eq!(
            pending.take_all(),
            [
                run("frame.view.tiles"),
                run("frame.view.details"),
                notice("hi")
            ]
        );
        assert!(pending.take_all().is_empty(), "taken once");
    }

    #[test]
    fn no_more_than_pending_max_wait_for_a_window() {
        // 13A second round, Y8: a script launching `files --run` in a loop while no window
        // takes them.
        let pending = PendingLinks::default();
        for i in 0..PENDING_MAX {
            assert!(pending.push(notice(&i.to_string())));
        }
        assert!(!pending.has_room());
        assert!(!pending.push(notice("one more")), "left out");
        assert_eq!(pending.take_all().len(), PENDING_MAX);
        assert!(pending.has_room(), "room again once a window took them");
    }

    #[test]
    fn registering_files_links_takes_book_links_too_and_removing_them_takes_all() {
        // A registry sandbox of the test's own: nothing Windows reads changes.
        let root = RegRoot::sandbox("links-book");
        let exe = std::path::Path::new(r"C:\Users\me\AppData\Local\Files\files.exe");
        assert!(LINK_SCHEMES.contains(&crate::cli::BOOK_SCHEME));
        register_links(&root, true, exe).unwrap();
        let ours: Vec<bool> = LINK_SCHEMES
            .iter()
            .map(|scheme| files_shell::scheme_is_ours(&root, scheme))
            .collect();
        register_links(&root, false, exe).unwrap();
        let left: Vec<bool> = LINK_SCHEMES
            .iter()
            .map(|scheme| files_shell::scheme_is_ours(&root, scheme))
            .collect();
        root.remove_sandbox().unwrap();
        assert!(LINK_SCHEMES.contains(&crate::cli::LINK_SCHEME));
        assert_eq!(ours, [true; 5]);
        assert_eq!(left, [false; 5]);
    }

    #[test]
    fn links_open_settings_or_say_why_not() {
        assert_eq!(
            link_answer("files-app://settings/"),
            LinkAnswer::Command {
                id: "settings.open".to_owned(),
                args: None
            }
        );
        // Stopping changes nothing anyone could abuse: these act at once.
        for (uri, id) in [
            ("files-app://link-serve-off", "link.serve-off"),
            ("files-app://link-disconnect", "link.disconnect"),
        ] {
            assert_eq!(
                link_answer(uri),
                LinkAnswer::Command {
                    id: id.to_owned(),
                    args: None
                },
                "{uri}"
            );
        }
        assert_eq!(link_answer("files-app://format-c"), notice(UNKNOWN_LINK));
    }

    #[test]
    fn serve_on_link_still_asks() {
        // DESIGN B-11: a web page opening files-app://link-serve-on gets a question inside
        // Files, never a silent switch. The answer is the command that asks first (its
        // test in link-actions.test.ts shows it asks); the link itself writes nothing.
        assert_eq!(
            link_answer("files-app://link-serve-on"),
            LinkAnswer::Command {
                id: "link.serve-on".to_owned(),
                args: None
            }
        );
        // Adding a PC asks too: Connect… opens at Link with nothing typed, and only its
        // Save and open keeps a PC.
        assert_eq!(
            link_answer("files-app://link-add"),
            LinkAnswer::ConnectLink { id: String::new() }
        );
    }

    #[test]
    fn links_switched_on_before_files_text_existed_are_registered_again() {
        use crate::cli::{BOOK_SCHEME, LINK_SCHEME, TEXT_SCHEME, VIEWER_SCHEME};
        let ours = |set: &'static [&'static str]| move |scheme: &str| set.contains(&scheme);
        assert_eq!(
            links_to_repair(ours(&[SCHEME, VIEWER_SCHEME])),
            [TEXT_SCHEME, BOOK_SCHEME, LINK_SCHEME]
        );
        assert!(
            links_to_repair(ours(&[
                SCHEME,
                VIEWER_SCHEME,
                TEXT_SCHEME,
                BOOK_SCHEME,
                LINK_SCHEME
            ]))
            .is_empty()
        );
        // Switched off, or switched on by another copy of Files: nothing is registered.
        assert!(links_to_repair(ours(&[VIEWER_SCHEME])).is_empty());
        assert!(links_to_repair(ours(&[])).is_empty());
    }
}
