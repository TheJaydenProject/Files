//! Explorer takeover in the app (DESIGN §7.11, FR-1, B-4): the Settings › Windows switches,
//! "Restart File Explorer", and `--restore-explorer`.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::PoisonError;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use files_core::{ErrorCode, IpcError};
use files_shell::{RegRoot, RestoreReport, Takeover, TakeoverError, TakeoverOptions};
use serde::{Deserialize, Serialize};

use crate::AppState;

/// The handoff stub files.exe carries (apps/handoff, built by build.rs); it's written out
/// only while takeover is on.
const STUB: &[u8] = include_bytes!(env!("FILES_OPEN_EXE"));
/// CREATE_NO_WINDOW, for taskkill.
const NO_WINDOW: u32 = 0x0800_0000;

/// What Files holds, as Settings shows it.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TakeoverState {
    pub folders: bool,
    pub win_e: bool,
    pub tray_holds_win_e: bool,
    /// The tray has Win+E now: Explorer let go of it (after "Restart File Explorer").
    #[serde(default)]
    pub win_e_held: bool,
}

/// Where the stub lives (§7.11): outside the exe's folder and the data folder alike, so
/// deleting either can't break Explorer.
pub fn stub_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|local| {
        PathBuf::from(local)
            .join(files_settings::APP_ID)
            .join("files-open.exe")
    })
}

fn takeover() -> Takeover {
    Takeover::new(RegRoot::user())
}

pub(crate) fn takeover_error(e: TakeoverError) -> IpcError {
    match e {
        TakeoverError::OwnedByOther { .. } => IpcError::new(ErrorCode::InUse, e.to_string()),
        TakeoverError::Registry(e) => IpcError::from(e),
    }
}

/// What Files holds now, read from the registry itself.
#[tauri::command]
pub fn takeover_status(state: tauri::State<'_, AppState>) -> TakeoverState {
    let held = takeover().status();
    TakeoverState {
        folders: held.folders,
        win_e: held.win_e,
        tray_holds_win_e: held.tray_holds_win_e,
        win_e_held: state.win_e_held.load(Ordering::SeqCst),
    }
}

/// The Settings › Windows switches: takes over what `request` asks for and gives back
/// the rest, then keeps `[explorer]` in step. Another app's value changes nothing.
///
/// The tray's hold on Win+E changes only when Explorer restarts (`explorer_restart`):
/// until then the running Explorer still answers, or still ignores, Win+E as it did.
#[tauri::command(async)]
pub fn takeover_set(
    state: tauri::State<'_, AppState>,
    request: TakeoverState,
) -> Result<TakeoverState, IpcError> {
    let options = options_for(&request);
    apply(options)?;
    let win_e_opens = if options.win_e { "files" } else { "explorer" };
    state
        .settings
        .set_configs(vec![
            ("explorer.folders", toml_edit::value(options.folders)),
            ("explorer.win_e_opens", toml_edit::value(win_e_opens)),
            (
                "explorer.tray_holds_win_e",
                toml_edit::value(options.tray_holds_win_e),
            ),
        ])
        .map_err(crate::commands::settings::to_ipc_error)?;
    Ok(takeover_status(state))
}

/// Takes over what `options` names, writing the stub first; nothing gives everything
/// back.
fn apply(options: TakeoverOptions) -> Result<(), IpcError> {
    if !(options.folders || options.win_e || options.tray_holds_win_e) {
        restore_explorer()?;
        return Ok(());
    }
    let stub = stub_path().ok_or_else(|| {
        IpcError::new(
            ErrorCode::NotFound,
            "Windows didn't say where your local app data folder is.",
        )
    })?;
    write_stub(&stub)?;
    let files_exe = std::env::current_exe()?;
    takeover()
        .enable(options, &stub, &files_exe)
        .map_err(takeover_error)
}

fn write_stub(stub: &Path) -> std::io::Result<()> {
    if std::fs::read(stub).is_ok_and(|now| now == STUB) {
        return Ok(());
    }
    if let Some(folder) = stub.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(stub, STUB)
}

/// Gives Win+E and folder opening back to Explorer and deletes the stub
/// (`--restore-explorer`, the switches off, and uninstalling).
pub fn restore_explorer() -> Result<RestoreReport, IpcError> {
    let report = takeover().restore().map_err(takeover_error)?;
    if let Some(stub) = report.stub.clone().or_else(stub_path) {
        let _ = std::fs::remove_file(stub);
    }
    Ok(report)
}

/// "Restart File Explorer (closes its windows)": Explorer reads DisabledHotkeys only as it
/// starts, so the tray's hold on Win+E changes here. The tray lets go before Explorer
/// restarts, so a restarted Explorer can take Win+E back, and takes it again after, once
/// the old Explorer is gone.
#[tauri::command(async)]
pub fn explorer_restart(state: tauri::State<'_, AppState>) -> Result<(), IpcError> {
    let hold = state.settings.config().explorer.tray_holds_win_e;
    tell_helper(&state, false);
    let before = explorer_pids();
    let _ = Command::new("taskkill.exe")
        .args(["/f", "/im", "explorer.exe"])
        .creation_flags(NO_WINDOW)
        .status();
    // Windows often starts the shell again by itself; a second start would open a folder
    // window instead.
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut restarted = false;
    while !restarted && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(200));
        restarted = explorer_pids().iter().any(|pid| !before.contains(pid));
    }
    if !restarted {
        Command::new("explorer.exe").spawn()?;
    }
    if hold {
        tell_helper(&state, true);
    }
    Ok(())
}

fn tell_helper(state: &AppState, hold: bool) {
    if let Some(helper) = state
        .helper
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
    {
        helper.hold_win_e(hold);
    }
}

fn explorer_pids() -> Vec<u32> {
    Command::new("tasklist.exe")
        .args(["/fi", "IMAGENAME eq explorer.exe", "/fo", "csv", "/nh"])
        .creation_flags(NO_WINDOW)
        .output()
        .map(|out| pids_in_tasklist(&String::from_utf8_lossy(&out.stdout)))
        .unwrap_or_default()
}

/// Whether Files holds Win+E or folder opening now, for `--exit`'s warning.
pub fn takeover_is_on() -> bool {
    takeover().status().is_on()
}

/// What to take over for the switches as set: the tray holds Win+E only while Win+E
/// opens Files.
fn options_for(wanted: &TakeoverState) -> TakeoverOptions {
    TakeoverOptions {
        folders: wanted.folders,
        win_e: wanted.win_e,
        tray_holds_win_e: wanted.win_e && wanted.tray_holds_win_e,
    }
}

/// The process ids in `tasklist /fo csv /nh` output; its "No tasks" line has none.
fn pids_in_tasklist(csv: &str) -> Vec<u32> {
    csv.lines()
        .filter_map(|line| line.split("\",\"").nth(1)?.parse().ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tray_holds_win_e_only_while_win_e_opens_files() {
        let asked = TakeoverState {
            folders: true,
            win_e: false,
            tray_holds_win_e: true,
            win_e_held: false,
        };
        let options = options_for(&asked);
        assert!(options.folders && !options.win_e);
        assert!(!options.tray_holds_win_e, "no tray hold without Win+E");
        let asked = TakeoverState {
            win_e: true,
            ..asked
        };
        assert!(options_for(&asked).tray_holds_win_e);
    }

    #[test]
    fn reads_explorer_pids_from_tasklist() {
        let csv = "\"explorer.exe\",\"12068\",\"Console\",\"1\",\"240,016 K\"\r\n\
                   \"explorer.exe\",\"9\",\"Console\",\"1\",\"1,024 K\"\r\n";
        assert_eq!(pids_in_tasklist(csv), [12068, 9]);
        assert!(
            pids_in_tasklist("INFO: No tasks are running which match the specified criteria.")
                .is_empty()
        );
    }
}
