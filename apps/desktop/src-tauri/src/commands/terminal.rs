//! The embedded terminal (Ctrl+J, DESIGN FR-15): shells by id, what they print sent to
//! the window that opened them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use files_core::{ErrorCode, IpcError};
use files_settings::TerminalShell;
use files_terminal::{Mark, Output, ShellChoice, ShellOptions};
use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;

use crate::AppState;

/// The open terminals.
#[derive(Default)]
pub struct Terminals {
    last: AtomicU32,
    sessions: Mutex<HashMap<u32, Terminal>>,
}

/// One terminal: its shell, and whether that shell takes Files' chords now.
struct Terminal {
    session: files_terminal::Session,
    shell: Arc<ShellState>,
}

/// What a terminal sends its window.
#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum TerminalEvent {
    /// What the shell printed, as base64.
    Output {
        data: String,
    },
    /// The shell ended (its exit code, when Windows could tell).
    Exit {
        code: Option<u32>,
    },
    // What the shell's integration says (DESIGN 7.8), from marks with its token only.
    /// The integration runs; `readline`: the hidden chords work.
    Ready {
        readline: bool,
    },
    /// At a prompt the shell is in `path`: a folder (`fs`) or another place.
    Where {
        path: String,
        fs: bool,
    },
    /// A prompt: the shell takes keys again.
    Prompt,
    /// A line was accepted: a command runs.
    Run,
    Went {
        path: String,
    },
    GoErr {
        path: String,
        message: String,
    },
    Ran {
        line: String,
    },
    Refused {
        line: String,
    },
    /// The typed line and the cursor in it, kept across a go-to.
    Line {
        text: String,
        cursor: u32,
    },
    /// A chord found nothing to act on.
    Nothing,
}

impl From<Mark> for TerminalEvent {
    fn from(mark: Mark) -> Self {
        match mark {
            Mark::Ready(readline) => Self::Ready { readline },
            Mark::WhereFs(path) => Self::Where { path, fs: true },
            Mark::WhereOther(path) => Self::Where { path, fs: false },
            Mark::Prompt => Self::Prompt,
            Mark::Run => Self::Run,
            Mark::Went(path) => Self::Went { path },
            Mark::GoErr(path, message) => Self::GoErr { path, message },
            Mark::Ran(line) => Self::Ran { line },
            Mark::Refused(line) => Self::Refused { line },
            Mark::Line(text, cursor) => Self::Line { text, cursor },
            Mark::None => Self::Nothing,
        }
    }
}

/// Whether a shell takes Files' chords now: its integration answered (with PSReadLine),
/// and it sits at a prompt rather than running a command.
#[derive(Debug, Default)]
pub struct ShellState {
    ready: AtomicBool,
    idle: AtomicBool,
}

impl ShellState {
    pub fn apply(&self, mark: &Mark) {
        match mark {
            Mark::Ready(readline) => self.ready.store(*readline, Ordering::SeqCst),
            Mark::Prompt => self.idle.store(true, Ordering::SeqCst),
            Mark::Run => self.idle.store(false, Ordering::SeqCst),
            _ => {}
        }
    }

    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::SeqCst)
    }

    pub fn is_idle(&self) -> bool {
        self.idle.load(Ordering::SeqCst)
    }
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
/// one message. The integration's marks with the session's token go after the output
/// they came in, and keep `shell` up to date; xterm.js shows nothing of them.
fn forward(output: &Output, shell: &ShellState, send: impl Fn(TerminalEvent) -> bool) {
    use base64::Engine as _;
    let parser = std::cell::RefCell::new(files_terminal::MarkParser::default());
    let encode = |bytes: &[u8]| TerminalEvent::Output {
        data: base64::engine::general_purpose::STANDARD.encode(bytes),
    };
    let send_all = |bytes: &[u8]| {
        if !send(encode(bytes)) {
            return false;
        }
        let Some(token) = &output.token else {
            return true;
        };
        let marks = files_terminal::parse_marks(bytes, token, &mut parser.borrow_mut());
        marks.into_iter().all(|mark| {
            shell.apply(&mark);
            send(mark.into())
        })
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
                if !send_all(&drain(chunk)) {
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
                if !rest.is_empty() && !send_all(&rest) {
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

fn sessions(state: &AppState) -> std::sync::MutexGuard<'_, HashMap<u32, Terminal>> {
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
    let options = ShellOptions {
        choice,
        program: program.as_deref(),
        history: &config.history,
        profile: true,
    };
    let (session, output) = files_terminal::spawn(&options, &cwd, request.cols, request.rows)?;
    let id = state.terminals.last.fetch_add(1, Ordering::Relaxed) + 1;
    let shell = Arc::new(ShellState::default());
    sessions(&state).insert(
        id,
        Terminal {
            session,
            shell: Arc::clone(&shell),
        },
    );
    std::thread::Builder::new()
        .name("terminal-forward".into())
        .spawn(move || {
            forward(&output, &shell, |event| channel.send(event).is_ok());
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
    let terminal = sessions.get_mut(&request.id).ok_or_else(gone)?;
    terminal.session.write(request.data.as_bytes())
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TerminalGoToRequest {
    pub id: u32,
    pub folder: String,
}

/// The shell goes to `folder` and keeps what is typed (the integration's hidden
/// Ctrl+Alt+Shift+F24): "Terminal follows pane" and Open terminal here. Its answer
/// arrives as a `went` or `goErr` event.
#[tauri::command(async)]
pub fn terminal_go_to(
    state: tauri::State<'_, AppState>,
    request: TerminalGoToRequest,
) -> Result<(), IpcError> {
    let mut sessions = sessions(&state);
    let terminal = sessions.get_mut(&request.id).ok_or_else(gone)?;
    if !terminal.shell.is_ready() {
        return Err(IpcError::new(
            ErrorCode::Unsupported,
            "the shell did not answer",
        ));
    }
    if !terminal.shell.is_idle() {
        return Err(IpcError::new(
            ErrorCode::Busy,
            "the shell is not taking what is typed",
        ));
    }
    terminal.session.go_to(&request.folder)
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
    let terminal = sessions.get(&request.id).ok_or_else(gone)?;
    terminal.session.resize(request.cols, request.rows)
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct TerminalCloseRequest {
    pub id: u32,
}

/// Ends the shell and closes its console (the panel closed, or a new shell replaces it).
#[tauri::command(async)]
pub fn terminal_close(state: tauri::State<'_, AppState>, request: TerminalCloseRequest) {
    let terminal = sessions(&state).remove(&request.id);
    if let Some(mut terminal) = terminal {
        terminal.session.kill();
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
        let output = Output {
            bytes,
            exit,
            token: None,
        };
        forward(&output, &ShellState::default(), |event| {
            sent.lock().unwrap().push(event);
            true
        });
        let sent = sent.into_inner().unwrap();
        let printed: String = sent
            .iter()
            .filter_map(|e| match e {
                TerminalEvent::Output { data } => Some(data.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(printed, "aGk=", "both chunks, in one piece");
        assert_eq!(sent.last(), Some(&TerminalEvent::Exit { code: Some(3) }));
    }

    #[test]
    fn the_shells_marks_reach_the_window_and_say_when_it_takes_keys() {
        let (bytes_tx, bytes) = mpsc::channel();
        let (exit_tx, exit) = mpsc::channel();
        bytes_tx
            .send(b"\x1b]7766;t0k;ready;1\x1b\\\x1b]7766;t0k;where;fs;C%3A%5Cwork\x1b\\".to_vec())
            .unwrap();
        bytes_tx
            .send(b"\x1b]7766;t0k;prompt\x1b\\".to_vec())
            .unwrap();
        // Something a program printed: no token, no event.
        bytes_tx
            .send(b"\x1b]7766;went;C%3A%5Cevil\x1b\\".to_vec())
            .unwrap();
        exit_tx.send(Some(0)).unwrap();
        let shell = ShellState::default();
        let sent = Mutex::new(Vec::new());
        let output = Output {
            bytes,
            exit,
            token: Some("t0k".into()),
        };
        forward(&output, &shell, |event| {
            sent.lock().unwrap().push(event);
            true
        });
        let sent = sent.into_inner().unwrap();
        let marks: Vec<&TerminalEvent> = sent
            .iter()
            .filter(|e| !matches!(e, TerminalEvent::Output { .. } | TerminalEvent::Exit { .. }))
            .collect();
        assert_eq!(
            marks,
            [
                &TerminalEvent::Ready { readline: true },
                &TerminalEvent::Where {
                    path: r"C:\work".into(),
                    fs: true
                },
                &TerminalEvent::Prompt,
            ]
        );
        assert!(shell.is_ready() && shell.is_idle());
        // A line accepted: the shell is busy until its next prompt.
        shell.apply(&files_terminal::Mark::Run);
        assert!(shell.is_ready() && !shell.is_idle());
    }
}
