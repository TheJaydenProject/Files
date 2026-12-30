//! `files-app://` links in the app (DESIGN §7.5, B-11): what one does in the window in
//! front, and the Settings › Windows switch that registers them.

use std::sync::PoisonError;

use files_core::IpcError;
use files_shell::{AppLink, RegRoot};
use serde::{Deserialize, Serialize};
use tauri::{EventTarget, Manager};
use tauri_specta::Event;

use crate::AppState;

/// The scheme "Register Files links" registers.
pub const SCHEME: &str = "files-app";
pub const UNKNOWN_LINK: &str = "Files didn't open that link: it isn't one Files knows.";
pub const LINK_NOT_BUILT: &str =
    "That link is for Link, which isn't part of Files yet, so nothing changed.";

/// What a `files-app://` link asks of the window in front.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum LinkAnswer {
    /// Run this command, as the palette would.
    Command { id: String },
    /// Say this.
    Notice { message: String },
}

/// A link is waiting for the window in front, which takes it with `link_pending`. A window
/// that wasn't loaded yet takes it as it starts.
#[derive(Debug, Clone, Serialize, specta::Type, tauri_specta::Event)]
pub struct LinkWaiting;

/// What `uri` does. Link's own links (Link comes in Slice 11) change nothing yet, so
/// there's nothing to ask about; once they do, `requires_confirmation` decides.
pub fn link_answer(uri: &str) -> LinkAnswer {
    let notice = |message: &str| LinkAnswer::Notice {
        message: message.to_owned(),
    };
    match files_shell::parse_files_app(uri) {
        Ok(AppLink::Settings) => LinkAnswer::Command {
            id: "settings.open".to_owned(),
        },
        Ok(
            AppLink::LinkServeOn
            | AppLink::LinkServeOff
            | AppLink::LinkDisconnect
            | AppLink::LinkAdd,
        ) => notice(LINK_NOT_BUILT),
        Err(_) => notice(UNKNOWN_LINK),
    }
}

/// A launch handed Files `--uri <uri>`: Files comes forward and the window in front
/// does what the link says.
pub fn open_link(app: &tauri::AppHandle, uri: &str) {
    let answer = link_answer(uri);
    *app.state::<AppState>()
        .pending_link
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(answer);
    crate::window::bring_forward(app);
    if let Some(window) = crate::window::front_window(app)
        && let Err(e) = LinkWaiting.emit_to(app, EventTarget::webview_window(window.label()))
    {
        tracing::warn!(error = %e, "the window in front wasn't told of a link");
    }
}

/// The link waiting for this window, if any; taking it leaves none.
#[tauri::command]
pub fn link_pending(state: tauri::State<'_, AppState>) -> Option<LinkAnswer> {
    state
        .pending_link
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
}

/// Whether `files-app://` links open this Files now.
#[tauri::command(async)]
pub fn links_registered() -> bool {
    files_shell::scheme_is_ours(&RegRoot::user(), SCHEME)
}

/// The links "Register Files links" registers: `files-app://`, `files.viewer:` and
/// `files.book:` (DESIGN §7.5, B-11).
pub const LINK_SCHEMES: [&str; 3] = [SCHEME, crate::cli::VIEWER_SCHEME, crate::cli::BOOK_SCHEME];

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
    fn registering_files_links_takes_book_links_too_and_removing_them_takes_all() {
        // A registry sandbox of the test's own: nothing Windows reads changes.
        let root = RegRoot::sandbox(&format!("links-book-{}", std::process::id()));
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
        assert_eq!(ours, [true, true, true]);
        assert_eq!(left, [false, false, false]);
    }

    #[test]
    fn links_open_settings_or_say_why_not() {
        assert_eq!(
            link_answer("files-app://settings/"),
            LinkAnswer::Command {
                id: "settings.open".to_owned()
            }
        );
        for uri in [
            "files-app://link-serve-on",
            "files-app://link-serve-off",
            "files-app://link-disconnect",
            "files-app://link-add",
        ] {
            assert_eq!(link_answer(uri), notice(LINK_NOT_BUILT), "{uri}");
        }
        assert_eq!(link_answer("files-app://format-c"), notice(UNKNOWN_LINK));
    }
}
