//! The embedded terminal (Ctrl+J, DESIGN FR-15): shells by id, what they print sent to
//! the window that opened them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use files_core::{ErrorCode, IpcError};
use files_settings::TerminalShell;
use files_terminal::{Output, ShellChoice};
use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;

use crate::AppState;

/// The open terminals.
#[derive(Default)]
pub struct Terminals {
    last: AtomicU32,
    sessions: Mutex<HashMap<u32, files_terminal::Session>>,
}

/// What a terminal sends its window.
#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum TerminalEvent {
    /// What the shell printed, as base64.
    Output { data: String },
    /// The shell ended (its exit code, when Windows could tell).
    Exit { code: Option<u32> },
}

/// Where a terminal starts: the pane's folder when it is one on this PC, else `home`
/// (an archive, a remote place or the drives list has no folder a shell can stand in).
fn start_folder(cwd: &str, home: &Path) -> PathBuf {
    let path = Path::new(cwd);
    if !cwd.contains("://") && path.is_absolute() && path.is_dir() {
        path.to_path_buf()
    } else {
        home.to_path_buf()
    }
}

/// At most this much of what the shell printed goes in one message.
const CHUNK: usize = 1 << 20;

/// Sends what `output` prints to `send` until the shell ends, then its exit code;
/// stops early when `send` says the window is gone. Pieces that arrive together go as
/// one message.
fn forward(output: &Output, send: impl Fn(TerminalEvent) -> bool) {
    use base64::Engine as _;
    let encode = |bytes: &[u8]| TerminalEvent::Output {
        data: base64::engine::general_purpose::STANDARD.encode(bytes),
    };
    let drain = |mut data: Vec<u8>| {
        while data.len() < CHUNK {
            match output.bytes.try_recv() {
                Ok(more) => data.extend(more),
                Err(_) => break,
            }
        }
        data
    };
    loop {
        match output.bytes.recv_timeout(Duration::from_millis(50)) {
            Ok(chunk) => {
                if !send(encode(&drain(chunk))) {
                    return;
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                let Ok(code) = output.exit.try_recv() else {
                    continue;
                };
                // The console may still hold the shell's last words.
                std::thread::sleep(Duration::from_millis(100));
                let rest = drain(Vec::new());
                if !rest.is_empty() && !send(encode(&rest)) {
                    return;
                }
                send(TerminalEvent::Exit { code });
                return;
            }
            Err(RecvTimeoutError::Disconnected) => {
                let code = output.exit.recv().ok().flatten();
                send(TerminalEvent::Exit { code });
                return;
            }
        }
    }
}

fn sessions(state: &AppState) -> std::sync::MutexGuard<'_, HashMap<u32, files_terminal::Session>> {
    state
        .terminals
        .sessions
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

fn gone() -> IpcError {
    IpcError::new(ErrorCode::NotFound, "That terminal has closed.")
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TerminalOpenRequest {
    /// The active pane's folder; a place that isn't a folder on this PC starts at home.
    pub cwd: String,
    pub cols: u16,
    pub rows: u16,
}

/// Starts a shell (`[terminal] shell`, `program`) for the panel; its output arrives on
/// `channel`. Returns the terminal's id.
#[tauri::command(async)]
pub fn terminal_open(
    state: tauri::State<'_, AppState>,
    request: TerminalOpenRequest,
    channel: Channel<TerminalEvent>,
) -> Result<u32, IpcError> {
    let config = state.settings.config().terminal.clone();
    let choice = match config.shell {
        TerminalShell::Auto => ShellChoice::Auto,
        TerminalShell::Pwsh => ShellChoice::Pwsh,
        TerminalShell::Powershell => ShellChoice::Powershell,
        TerminalShell::Cmd => ShellChoice::Cmd,
    };
    let program = config.program.trim();
    let program = (!program.is_empty()).then(|| PathBuf::from(program));
    let home = std::env::var_os("USERPROFILE").map_or_else(|| PathBuf::from(r"C:\"), PathBuf::from);
    let cwd = start_folder(&request.cwd, &home);
    let (session, output) =
        files_terminal::spawn(choice, program.as_deref(), &cwd, request.cols, request.rows)?;
    let id = state.terminals.last.fetch_add(1, Ordering::Relaxed) + 1;
    sessions(&state).insert(id, session);
    std::thread::Builder::new()
        .name("terminal-forward".into())
        .spawn(move || {
            forward(&output, |event| channel.send(event).is_ok());
        })
        .map_err(|e| {
            IpcError::new(
                ErrorCode::Internal,
                "The terminal's output can't reach the window.",
            )
            .with_detail(e.to_string())
        })?;
    Ok(id)
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TerminalWriteRequest {
    pub id: u32,
    /// What was typed, as the terminal sends it (keys as escape sequences).
    pub data: String,
}

/// What was typed in the panel, for the shell.
#[tauri::command(async)]
pub fn terminal_write(
    state: tauri::State<'_, AppState>,
    request: TerminalWriteRequest,
) -> Result<(), IpcError> {
    let mut sessions = sessions(&state);
    let session = sessions.get_mut(&request.id).ok_or_else(gone)?;
    session.write(request.data.as_bytes())
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TerminalResizeRequest {
    pub id: u32,
    pub cols: u16,
    pub rows: u16,
}

/// The panel's new size, in characters.
#[tauri::command(async)]
pub fn terminal_resize(
    state: tauri::State<'_, AppState>,
    request: TerminalResizeRequest,
) -> Result<(), IpcError> {
    let sessions = sessions(&state);
    let session = sessions.get(&request.id).ok_or_else(gone)?;
    session.resize(request.cols, request.rows)
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct TerminalCloseRequest {
    pub id: u32,
}

/// Ends the shell and closes its console (the panel closed, or a new shell replaces it).
#[tauri::command(async)]
pub fn terminal_close(state: tauri::State<'_, AppState>, request: TerminalCloseRequest) {
    let session = sessions(&state).remove(&request.id);
    if let Some(mut session) = session {
        session.kill();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    #[test]
    fn a_terminal_starts_in_the_panes_folder_or_at_home() {
        let d = tempfile::tempdir().unwrap();
        let home = Path::new(r"C:\Users\someone");
        let folder = d.path().display().to_string();
        assert_eq!(start_folder(&folder, home), d.path());
        // Not a folder on this PC: an archive, a remote place, a folder gone, nothing.
        for cwd in [
            r"zip://C:\a.zip|inner",
            "ssh://host/home",
            "pc://This PC",
            r"C:\no-such-folder-here",
            "",
        ] {
            assert_eq!(start_folder(cwd, home), home, "{cwd}");
        }
    }

    #[test]
    fn output_goes_to_the_window_then_the_exit_code() {
        let (bytes_tx, bytes) = mpsc::channel();
        let (exit_tx, exit) = mpsc::channel();
        bytes_tx.send(b"h".to_vec()).unwrap();
        bytes_tx.send(b"i".to_vec()).unwrap();
        exit_tx.send(Some(3)).unwrap();
        let sent = Mutex::new(Vec::new());
        forward(&Output { bytes, exit }, |event| {
            sent.lock().unwrap().push(event);
            true
        });
        let sent = sent.into_inner().unwrap();
        let printed: String = sent
            .iter()
            .filter_map(|e| match e {
                TerminalEvent::Output { data } => Some(data.clone()),
                TerminalEvent::Exit { .. } => None,
            })
            .collect();
        assert_eq!(printed, "aGk=", "both chunks, in one piece");
        assert_eq!(sent.last(), Some(&TerminalEvent::Exit { code: Some(3) }));
    }
}
