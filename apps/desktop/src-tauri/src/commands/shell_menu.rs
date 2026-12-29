//! The Windows menu (DESIGN Part II: Shift+F10 shows "the Windows shell menu for the
//! selection") and the Windows menu entries pinned into Files' row menu (B-9).

use std::sync::mpsc;
use std::time::Duration;

use files_core::{ErrorCode, IpcError};
use files_settings::ContextMenuConfig;
use files_shell::Pinned;
use files_win::ShellChosen;
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::commands::ops::{Items, refuse_unreachable, resolve};

/// Why the Windows menu won't take a name only `\\?\` reaches (B-19): its entries would
/// act on another file, or none.
const MENU_CANT: &str = "The Windows menu can't act on it under that name: use Files' own menu, or rename it first (F2).";

#[derive(Debug, Deserialize, specta::Type)]
pub struct ShellMenuRequest {
    pub items: Items,
    /// Where it opens, in the window's client pixels (the page's times its pixel ratio).
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct PinnedRunRequest {
    pub items: Items,
    /// One of `[[context_menu.pinned]]`'s verbs.
    pub verb: String,
}

/// What was picked in the Windows menu.
#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum ShellMenuChoice {
    Nothing,
    Ran,
    /// Rename: the page renames in place.
    Rename,
}

/// Shows the Windows menu for the selection and runs the entry picked; Rename comes back
/// for the page to do.
#[tauri::command(async)]
pub fn shell_menu_show(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: ShellMenuRequest,
) -> Result<ShellMenuChoice, IpcError> {
    let paths = resolve(request.items, &window, &state)?;
    one_folder(&paths)?;
    refuse_unreachable(&paths, MENU_CANT)?;
    let origin = window.inner_position().map_err(window_error)?;
    #[allow(clippy::cast_possible_truncation)] // client pixels fit an i32
    let at = (
        origin.x + request.x.round() as i32,
        origin.y + request.y.round() as i32,
    );
    let chosen = on_window_thread(&window, move |hwnd| files_win::shell_menu(hwnd, &paths, at))?;
    Ok(match chosen {
        ShellChosen::Nothing => ShellMenuChoice::Nothing,
        ShellChosen::Ran(_) => ShellMenuChoice::Ran,
        ShellChosen::Rename => ShellMenuChoice::Rename,
    })
}

/// Runs a pinned Windows menu entry on the selection; the first time one takes longer than
/// `[context_menu] timeout_ms`, the words saying which and how long (B-9).
#[tauri::command(async)]
pub fn shell_pinned_run(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: PinnedRunRequest,
) -> Result<Option<String>, IpcError> {
    let config = state.settings.config();
    let pinned = pinned_for(&config.context_menu, &request.verb)?;
    let paths = resolve(request.items, &window, &state)?;
    one_folder(&paths)?;
    refuse_unreachable(&paths, MENU_CANT)?;
    let timeout = Duration::from_millis(u64::from(config.context_menu.timeout_ms));
    let verb = pinned.verb.clone();
    let mut slow = state
        .slow_pinned
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (ran, report) = slow.run(&pinned, timeout, || {
        on_window_thread(&window, move |hwnd| {
            files_win::shell_invoke(hwnd, &paths, &verb)
        })
        .map_err(|e| std::io::Error::other(e.message))
    });
    if let Some(report) = &report {
        tracing::warn!(%report, "a pinned menu entry was slow");
    }
    ran?;
    Ok(report)
}

/// The pinned entry `verb` names, as the settings pin it (B-9): the page may ask only for
/// an entry the settings pin, never for any verb Windows knows.
fn pinned_for(config: &ContextMenuConfig, verb: &str) -> Result<Pinned, IpcError> {
    config
        .pinned
        .iter()
        .find(|entry| entry.verb == verb)
        .map(|entry| Pinned {
            verb: entry.verb.clone(),
            title: entry.title.clone(),
        })
        .ok_or_else(|| {
            IpcError::new(
                ErrorCode::Invalid,
                format!("“{verb}” isn't a Windows menu entry pinned in the settings."),
            )
        })
}

/// Runs `show` with the window's handle on its own thread, where Windows' menus get their
/// messages, and waits for its answer.
fn on_window_thread<T: Send + 'static>(
    window: &tauri::Window,
    show: impl FnOnce(isize) -> std::io::Result<T> + Send + 'static,
) -> Result<T, IpcError> {
    let hwnd = window.hwnd().map_err(window_error)?.0 as isize;
    let (tx, rx) = mpsc::channel();
    window
        .run_on_main_thread(move || {
            let _ = tx.send(show(hwnd));
        })
        .map_err(window_error)?;
    let shown = rx.recv().map_err(|_| {
        IpcError::new(
            ErrorCode::Internal,
            "The window closed before the menu answered.",
        )
    })?;
    Ok(shown?)
}

/// Whether `paths` share one folder, as the Windows menu needs: search results can come
/// from many.
fn one_folder(paths: &[std::path::PathBuf]) -> Result<(), IpcError> {
    let folder_of = |path: &std::path::PathBuf| {
        path.parent()
            .map(|parent| parent.as_os_str().to_string_lossy().to_lowercase())
    };
    match paths.first().map(folder_of) {
        Some(first) if paths.iter().any(|path| folder_of(path) != first) => Err(IpcError::new(
            ErrorCode::Unsupported,
            "The Windows menu works on items in one folder. Choose items from one folder, or use Files' own menu.",
        )),
        _ => Ok(()),
    }
}

fn window_error(e: tauri::Error) -> IpcError {
    IpcError::new(
        ErrorCode::Internal,
        "The window couldn't show the Windows menu.",
    )
    .with_detail(e.to_string())
}

#[cfg(test)]
mod tests {
    use files_settings::PinnedEntry;

    use super::*;

    #[test]
    fn only_an_entry_the_settings_pin_runs() {
        let config = ContextMenuConfig {
            pinned: vec![PinnedEntry {
                verb: "scan".to_owned(),
                title: "Scan with Defender".to_owned(),
            }],
            ..ContextMenuConfig::default()
        };
        let scan = pinned_for(&config, "scan").unwrap();
        assert_eq!(scan.title, "Scan with Defender", "the settings' own title");
        // The page may ask for any verb Windows knows; only the pinned ones run.
        let refused = pinned_for(&config, "delete").unwrap_err();
        assert_eq!(refused.code, ErrorCode::Invalid);
    }

    #[test]
    fn the_windows_menu_needs_items_in_one_folder() {
        use std::path::PathBuf;
        let paths = |all: &[&str]| all.iter().map(PathBuf::from).collect::<Vec<_>>();
        assert!(one_folder(&paths(&[r"C:\a\x.txt", r"C:\a\y.txt"])).is_ok());
        // Windows doesn't tell C:\A from c:\a.
        assert!(one_folder(&paths(&[r"C:\A\x.txt", r"c:\a\y.txt"])).is_ok());
        // Search results from two folders.
        let refused = one_folder(&paths(&[r"C:\a\report.txt", r"D:\b\notes.txt"])).unwrap_err();
        assert_eq!(refused.code, ErrorCode::Unsupported);
        assert_eq!(
            refused.message,
            "The Windows menu works on items in one folder. Choose items from one folder, or use Files' own menu."
        );
    }
}
