//! Main's side of the resident helper (DESIGN §6.1, §7.3): the tray's choices, the note
//! when the helper was restarted, hiding to the tray, and starting the helper at sign-in.

use std::sync::PoisonError;
use std::sync::atomic::Ordering;

use files_capture::TrayItem;
use files_settings::Config;
use tauri::Manager;
use tauri_specta::Event;

use crate::AppState;
use crate::cli::TrayAction;
use crate::commands::links::{LinkAnswer, hand_to_front};
use crate::commands::settings::SettingValue;

/// Sent to the windows after main restarted a helper that stopped answering (§10).
#[derive(Debug, Clone, serde::Serialize, specta::Type, tauri_specta::Event)]
pub struct HelperRestarted;

/// Sent to a window as it hides to the tray: its page stops what plays or holds a file
/// (13A fix X3: preview sound played on with no window).
#[derive(Debug, Clone, serde::Serialize, specta::Type, tauri_specta::Event)]
pub struct HidToTray;

/// The helper's role for main's: `capture`, or `capture-<hash>` for a chosen data folder.
pub fn helper_role(main_role: &str) -> String {
    main_role.replacen("main", "capture", 1)
}

/// The capture pipe of the helper `role` names, for this user (DESIGN §7.3).
pub fn helper_pipe(role: &str) -> std::io::Result<String> {
    Ok(files_ipc::pipe_name(
        role,
        &files_ipc::sid_hash(&files_win::user_sid()?),
    ))
}

/// What a tray choice does in main. The tray is this PC's own (its pipe takes only this
/// user), so "Server mode: off", picked, turns it on at once, as Settings would.
pub fn tray_action(app: &tauri::AppHandle, item: TrayItem) {
    if let Some((key, on)) = tray_setting(&item) {
        if let Err(e) = crate::commands::settings::set_from_files(app, key, SettingValue::Bool(on))
        {
            tracing::warn!(key, error = %e.message, "a tray choice wasn't saved");
        }
        return;
    }
    match item {
        TrayItem::Show => crate::window::show_files(app),
        TrayItem::NewWindow => crate::commands::instance::open_window_at(app, None),
        TrayItem::WinE => crate::commands::instance::open_win_e_window(app),
        TrayItem::Exit => {
            // Exit Files ends the helper too, once main has quit.
            begin_quit(&app.state::<AppState>().tray_exit, true);
            crate::commands::instance::quit(app);
        }
        TrayItem::Disconnect => crate::commands::link::disconnect(&app.state::<AppState>()),
        TrayItem::Connect(id) => {
            if let Err(e) = crate::commands::link::open_link_window(app, &id) {
                hand_to_front(app, LinkAnswer::Notice { message: e.message });
            }
        }
        TrayItem::AddRemote => hand_to_front(app, LinkAnswer::ConnectLink { id: String::new() }),
        TrayItem::LinkSettings => hand_to_front(
            app,
            LinkAnswer::Command {
                id: "link.settings".to_owned(),
                args: None,
            },
        ),
        // Settings, taken above.
        TrayItem::ServeOn | TrayItem::ServeOff | TrayItem::BlankOn | TrayItem::BlankOff => {}
    }
}

/// The switch a tray choice sets, and to what.
pub fn tray_setting(item: &TrayItem) -> Option<(&'static str, bool)> {
    match item {
        TrayItem::ServeOn => Some(("link.serve", true)),
        TrayItem::ServeOff => Some(("link.serve", false)),
        TrayItem::BlankOn => Some(("blank.while_viewing", true)),
        TrayItem::BlankOff => Some(("blank.while_viewing", false)),
        _ => None,
    }
}

/// The tray choice `--tray <action>` names; Keep awake is the helper's own.
pub fn tray_item_for(action: TrayAction) -> Option<TrayItem> {
    match action {
        TrayAction::Show => Some(TrayItem::Show),
        TrayAction::NewWindow => Some(TrayItem::NewWindow),
        TrayAction::Disconnect => Some(TrayItem::Disconnect),
        TrayAction::ServeOn => Some(TrayItem::ServeOn),
        TrayAction::ServeOff => Some(TrayItem::ServeOff),
        TrayAction::KeepAwakeOn | TrayAction::KeepAwakeOff => None,
    }
}

/// `--tray <action>`: the tray's choice, or Keep awake, which main asks the helper for.
/// SIMPLIFICATION: on Files' first launch the helper may not be connected yet; Keep awake
/// is then only logged.
pub fn tray_launch(app: &tauri::AppHandle, action: TrayAction) {
    if let Some(item) = tray_item_for(action) {
        tray_action(app, item);
        return;
    }
    let on = action == TrayAction::KeepAwakeOn;
    let state = app.state::<AppState>();
    let asked = state
        .helper
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .map(|helper| helper.set_awake(on));
    match asked {
        Some(Ok(())) => {}
        Some(Err(e)) => tracing::warn!(error = %e, "the helper didn't take Keep awake"),
        None => tracing::warn!("no helper runs to keep this PC awake"),
    }
}

/// A quit begins, from Exit Files in the tray (`from_tray`) or anywhere else: only the
/// tray's Exit ends a resident helper with Files, so one asked about and cancelled doesn't
/// count for a later quit (review H11).
pub fn begin_quit(tray_exit: &std::sync::atomic::AtomicBool, from_tray: bool) {
    tray_exit.store(from_tray, Ordering::SeqCst);
}

/// Main restarted the helper: the windows say so.
pub fn helper_restarted(app: &tauri::AppHandle) {
    tracing::warn!("the resident helper stopped answering; restarted it");
    if let Err(e) = HelperRestarted.emit(app) {
        tracing::warn!(error = %e, "the windows weren't told the helper restarted");
    }
}

/// `window.close_to_tray`: the last window hides while the tray icon is there to bring it
/// back (with no helper, closing quits as before).
pub fn hides_to_tray(state: &AppState, is_last: bool) -> bool {
    is_last
        && state.settings.config().window.close_to_tray
        && state
            .helper
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .is_some_and(files_capture::Supervisor::is_connected)
}

/// Hides `window` to the tray; the first time ever, a toast says Files is still there.
pub fn hide_to_tray(window: &tauri::Window, state: &AppState) {
    // Told first, so the page pauses before nothing shows it. Only the last main window
    // hides this way, so telling every window stops nothing anyone sees.
    if let Err(e) = HidToTray.emit(window) {
        tracing::warn!(error = %e, "the window wasn't told it hid to the tray");
    }
    // No preview handler holds a file while nothing shows it (13A fix X5).
    crate::commands::preview::release_all();
    let _ = window.hide();
    if state.tray_told.swap(true, Ordering::SeqCst) {
        return;
    }
    state.save_flags();
    std::thread::spawn(|| {
        let _com = files_win::ComApartment::enter();
        let shown = files_win::show_toast(
            files_settings::APP_ID,
            "Files is still running in the tray",
            "Click its icon to come back. Ctrl+Shift+Q in Files exits.",
        );
        if let Err(e) = shown {
            tracing::warn!(error = %e, "the tray note didn't show");
        }
    });
}

/// `[captures] at_login` (DESIGN §6.1): Windows starts this Files' helper at sign-in.
/// Only the everyday Files writes it, never a debug build or a chosen data folder, which
/// would put a test build in your sign-in.
pub fn apply_at_login(role: &str, config: &Config) {
    if cfg!(debug_assertions) || role != "main" {
        return;
    }
    let Ok(files_exe) = std::env::current_exe() else {
        return;
    };
    let root = files_shell::RegRoot::user();
    if let Err(e) = files_shell::set_helper_at_login(&root, &files_exe, helper_is_resident(config))
    {
        tracing::warn!(error = %e, "the helper's sign-in start wasn't changed");
    }
}

/// Whether the helper runs from sign-in and stays when main quits: capture mode at
/// login, or the tray holding Win+E or the snip key holding Win+Shift+S, which Explorer
/// then no longer answers (A-5).
pub fn helper_is_resident(config: &Config) -> bool {
    config.captures.at_login || holds_a_key_explorer_gave_up(config)
}

/// Whether the helper holds a key Explorer was told to leave: Win+E for the tray, or
/// Win+Shift+S for the snip key.
fn holds_a_key_explorer_gave_up(config: &Config) -> bool {
    config.explorer.tray_holds_win_e || config.captures.snip
}

/// Whether the helper ends when main does: after Exit Files, when it isn't resident, or
/// for a chosen data folder, which never is.
pub fn helper_exits_with_main(state: &AppState) -> bool {
    helper_exits(
        state.tray_exit.load(Ordering::SeqCst),
        &state.settings.config(),
        &state.role,
    )
}

/// `helper_exits_with_main`, over what it reads. While the helper holds Win+E or
/// Win+Shift+S, Explorer doesn't answer them, so it stays even after Exit Files.
fn helper_exits(tray_exit: bool, config: &Config, role: &str) -> bool {
    if role != "main" {
        return true;
    }
    !holds_a_key_explorer_gave_up(config) && (tray_exit || !helper_is_resident(config))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_choices_change_the_settings_they_name() {
        assert_eq!(tray_setting(&TrayItem::ServeOn), Some(("link.serve", true)));
        assert_eq!(
            tray_setting(&TrayItem::ServeOff),
            Some(("link.serve", false))
        );
        assert_eq!(
            tray_setting(&TrayItem::BlankOn),
            Some(("blank.while_viewing", true))
        );
        assert_eq!(
            tray_setting(&TrayItem::BlankOff),
            Some(("blank.while_viewing", false))
        );
        assert_eq!(tray_setting(&TrayItem::Disconnect), None);
        // `--tray` names the same choices; Keep awake is the helper's own.
        use crate::cli::TrayAction;
        assert_eq!(tray_item_for(TrayAction::ServeOn), Some(TrayItem::ServeOn));
        assert_eq!(
            tray_item_for(TrayAction::ServeOff),
            Some(TrayItem::ServeOff)
        );
        assert_eq!(
            tray_item_for(TrayAction::Disconnect),
            Some(TrayItem::Disconnect)
        );
        assert_eq!(tray_item_for(TrayAction::KeepAwakeOn), None);
    }

    #[test]
    fn the_helper_takes_mains_name() {
        assert_eq!(helper_role("main"), "capture");
        assert_eq!(helper_role("main-1a2b3c4d"), "capture-1a2b3c4d");
    }

    #[test]
    fn only_the_trays_own_exit_ends_a_resident_helper() {
        // at_login keeps the helper resident; Exit Files in the tray ends it with Files.
        let config = Config::default();
        let tray_exit = std::sync::atomic::AtomicBool::new(false);
        begin_quit(&tray_exit, true);
        assert!(helper_exits(
            tray_exit.load(Ordering::SeqCst),
            &config,
            "main"
        ));
        // That Exit was asked about and cancelled; later the last window closes: the
        // resident helper stays (review H11).
        begin_quit(&tray_exit, false);
        assert!(!helper_exits(
            tray_exit.load(Ordering::SeqCst),
            &config,
            "main"
        ));
    }

    #[test]
    fn the_helper_stays_while_it_holds_win_e() {
        let mut config = Config::default();
        assert!(!helper_exits(false, &config, "main"), "at_login: resident");
        assert!(helper_exits(true, &config, "main"), "Exit Files ends it");
        config.explorer.tray_holds_win_e = true;
        assert!(
            !helper_exits(true, &config, "main"),
            "Explorer ignores Win+E then, so the helper stays"
        );
        assert!(
            helper_exits(false, &config, "main-1a2b3c4d"),
            "a chosen data folder's helper never stays"
        );
    }

    #[test]
    fn the_helper_stays_while_it_holds_the_snip_key() {
        // With S in DisabledHotkeys only the helper answers Win+Shift+S: it starts at
        // sign-in and stays after Exit Files, as for Win+E (A-5).
        let mut config = Config::default();
        config.captures.at_login = false;
        config.captures.snip = true;
        assert!(helper_is_resident(&config));
        assert!(
            !helper_exits(true, &config, "main"),
            "Exit Files leaves it holding the key"
        );
        assert!(
            helper_exits(true, &config, "main-1a2b3c4d"),
            "a data folder of its own never holds it"
        );
    }

    #[test]
    fn holding_win_e_keeps_the_helper_resident() {
        let mut config = Config::default();
        config.captures.at_login = false;
        assert!(!helper_is_resident(&config));
        config.explorer.tray_holds_win_e = true;
        assert!(
            helper_is_resident(&config),
            "with E in DisabledHotkeys only the helper answers Win+E"
        );
    }
}
