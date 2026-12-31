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
use tauri::Manager;
use tauri::ipc::Channel;

use crate::AppState;

/// The open terminals, each with the window that opened it.
#[derive(Default)]
pub struct Terminals {
    last: AtomicU32,
    sessions: Mutex<Owned<Terminal>>,
}

impl Terminals {
    fn lock(&self) -> std::sync::MutexGuard<'_, Owned<Terminal>> {
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A closed window's shells end with it (final review B-2): none runs on unseen.
    pub fn close_window(&self, window: &str) {
        let ended = self.lock().remove_window(window);
        for mut terminal in ended {
            terminal.session.kill();
        }
    }

    /// How many terminals run a program now: their integration says a line runs.
    /// SIMPLIFICATION: cmd and shells without the integration can't tell, and don't count.
    pub fn programs_running(&self) -> usize {
        self.lock().values().filter(|t| t.runs_program()).count()
    }

    /// How many of `window`'s terminals run a program now, as `programs_running` counts.
    pub fn programs_running_in(&self, window: &str) -> usize {
        self.lock()
            .in_window(window)
            .filter(|t| t.runs_program())
            .count()
    }

    /// Terminal `id`'s shell ended (or its window went): it's gone from the list.
    fn ended(&self, id: u32) {
        if let Some(mut terminal) = self.lock().ended(id) {
            terminal.session.kill();
        }
    }
}

/// One terminal: its shell, and whether that shell takes Files' chords now.
struct Terminal {
    session: files_terminal::Session,
    shell: Arc<ShellState>,
}

impl Terminal {
    fn runs_program(&self) -> bool {
        self.shell.is_ready() && !self.shell.is_idle()
    }
}

/// Whether closing a window asks first because programs run in its terminals: not the
/// last window, whose closing quits Files and asks the quit question instead.
pub fn closing_window_asks(is_last: bool, programs_here: usize) -> bool {
    !is_last && programs_here > 0
}

/// Sent to a window of panes asked to close while programs run in its terminals: they
/// would end with it, so it asks first (Close anyway or Cancel).
#[derive(Debug, Clone, Serialize, specta::Type, tauri_specta::Event)]
pub struct WindowCloseAsked {
    /// Its terminals running a program now.
    pub programs: u32,
}

/// Asks `window` before it closes on the programs running in its terminals.
pub fn ask_before_closing(window: &tauri::Window, programs: usize) {
    use tauri_specta::Event;
    let asked = WindowCloseAsked {
        programs: u32::try_from(programs).unwrap_or(u32::MAX),
    };
    if let Err(e) = asked.emit_to(window, window.label()) {
        tracing::warn!(error = %e, "the window wasn't asked before closing on its programs");
    }
}

/// Close anyway: this window's terminals end, then it closes, with nothing left to ask
/// about.
#[tauri::command]
pub fn window_close_anyway(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
) -> Result<(), IpcError> {
    state.terminals.close_window(window.label());
    window.close().map_err(|e| {
        IpcError::new(ErrorCode::Internal, "The window didn't close.").with_detail(e.to_string())
    })
}

/// Terminals by id, each kept with the label of the window that opened it: only that
/// window reaches it, and its closing ends it (final review B-2).
struct Owned<S> {
    by_id: HashMap<u32, (String, S)>,
}

impl<S> Default for Owned<S> {
    fn default() -> Self {
        Self {
            by_id: HashMap::new(),
        }
    }
}

impl<S> Owned<S> {
    fn insert(&mut self, id: u32, window: &str, session: S) {
        self.by_id.insert(id, (window.to_owned(), session));
    }

    /// Terminal `id` when `window` opened it; another window's is as good as gone.
    fn get_mut(&mut self, id: u32, window: &str) -> Option<&mut S> {
        self.by_id
            .get_mut(&id)
            .filter(|(owner, _)| owner == window)
            .map(|(_, session)| session)
    }

    /// Takes terminal `id` out when `window` opened it.
    fn remove(&mut self, id: u32, window: &str) -> Option<S> {
        if !self
            .by_id
            .get(&id)
            .is_some_and(|(owner, _)| owner == window)
        {
            return None;
        }
        self.by_id.remove(&id).map(|(_, session)| session)
    }

    /// Takes out every terminal `window` opened (the window closed).
    fn remove_window(&mut self, window: &str) -> Vec<S> {
        let ids: Vec<u32> = self
            .by_id
            .iter()
            .filter(|(_, (owner, _))| owner == window)
            .map(|(id, _)| *id)
            .collect();
        ids.into_iter()
            .filter_map(|id| self.by_id.remove(&id).map(|(_, session)| session))
            .collect()
    }

    /// Takes terminal `id` out whichever window opened it (its shell ended).
    fn ended(&mut self, id: u32) -> Option<S> {
        self.by_id.remove(&id).map(|(_, session)| session)
    }

    fn values(&self) -> impl Iterator<Item = &S> {
        self.by_id.values().map(|(_, session)| session)
    }

    /// The terminals `window` opened.
    fn in_window<'a>(&'a self, window: &'a str) -> impl Iterator<Item = &'a S> {
        self.by_id
            .values()
            .filter(move |(owner, _)| owner == window)
            .map(|(_, session)| session)
    }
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
/// they came in, and keep `shell` up to date; xterm.js shows nothing of them. For a shell
/// without Files' script, with `standard` on (`[terminal] marks`), the folder marks its
/// prompt prints (OSC 7, OSC 9;9; B-33) go too: they only ever say where it is.
fn forward(
    output: &Output,
    shell: &ShellState,
    standard: bool,
    send: impl Fn(TerminalEvent) -> bool,
) {
    use base64::Engine as _;
    let parser = std::cell::RefCell::new(files_terminal::MarkParser::default());
    // This PC's name, which OSC 7's file:// address may give.
    let host = std::env::var("COMPUTERNAME").unwrap_or_default();
    // The WSL distros a mark may name (X16), read once: none are read unless marks are on.
    let distros = if standard {
        files_vfs::wsl_distros()
    } else {
        Vec::new()
    };
    let encode = |bytes: &[u8]| TerminalEvent::Output {
        data: base64::engine::general_purpose::STANDARD.encode(bytes),
    };
    let send_all = |bytes: &[u8]| {
        if !send(encode(bytes)) {
            return false;
        }
        let Some(token) = &output.token else {
            if !standard {
                return true;
            }
            // Unguarded: they may only say where the shell is (WhereFs), never touch
            // `shell`, whose state decides when Files types into it.
            let marks =
                files_terminal::parse_standard_marks(bytes, &host, &mut parser.borrow_mut());
            return marks
                .into_iter()
                .filter(|mark| files_terminal::names_a_known_place(mark, &distros))
                .all(|mark| send(mark.into()));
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

fn sessions(state: &AppState) -> std::sync::MutexGuard<'_, Owned<Terminal>> {
    state.terminals.lock()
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

/// Starts a shell (`[terminal] shell`, `program`) for the panel of `window`; its output
/// arrives on `channel`. Returns the terminal's id, which only that window reaches.
#[tauri::command(async)]
pub fn terminal_open(
    window: tauri::Window,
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
        window.label(),
        Terminal {
            session,
            shell: Arc::clone(&shell),
        },
    );
    let app = window.app_handle().clone();
    let standard = config.marks;
    std::thread::Builder::new()
        .name("terminal-forward".into())
        .spawn(move || {
            forward(&output, &shell, standard, |event| {
                channel.send(event).is_ok()
            });
            // The shell ended (or its window went): a later write hears it's gone.
            app.state::<AppState>().terminals.ended(id);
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
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: TerminalWriteRequest,
) -> Result<(), IpcError> {
    let mut sessions = sessions(&state);
    let terminal = sessions
        .get_mut(request.id, window.label())
        .ok_or_else(gone)?;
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
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: TerminalGoToRequest,
) -> Result<(), IpcError> {
    let mut sessions = sessions(&state);
    let terminal = sessions
        .get_mut(request.id, window.label())
        .ok_or_else(gone)?;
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
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: TerminalResizeRequest,
) -> Result<(), IpcError> {
    let mut sessions = sessions(&state);
    let terminal = sessions
        .get_mut(request.id, window.label())
        .ok_or_else(gone)?;
    terminal.session.resize(request.cols, request.rows)
}

/// A link a program printed in the terminal (OSC 8) that may open in the browser: http
/// or https with a host, no spaces or control characters (final review B-9).
fn web_link(text: &str) -> Option<&str> {
    let lower = text.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))?;
    let has_host = rest
        .split(['/', '?', '#'])
        .next()
        .is_some_and(|host| !host.is_empty());
    let is_clean = !text.chars().any(|c| c.is_whitespace() || c.is_control());
    (has_host && is_clean && text.len() <= 2048).then_some(text)
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct TerminalLinkRequest {
    pub url: String,
}

/// Opens a web link the terminal showed, in the browser, once the person said yes in
/// Files' own question.
#[tauri::command(async)]
pub fn terminal_open_link(request: TerminalLinkRequest) -> Result<(), IpcError> {
    let url = web_link(&request.url).ok_or_else(|| {
        IpcError::new(
            ErrorCode::Invalid,
            "Only web links (http and https) open from the terminal.",
        )
    })?;
    open_in_browser(url).map_err(IpcError::from)
}

/// Opens `url` in the default browser. A test never starts one.
fn open_in_browser(url: &str) -> std::io::Result<()> {
    #[cfg(test)]
    return Err(std::io::Error::other(format!(
        "a test would have opened {url} in the browser"
    )));
    #[cfg(not(test))]
    files_win::shell_open(Path::new(url))
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct TerminalCloseRequest {
    pub id: u32,
}

/// Ends the shell and closes its console (the panel closed, or a new shell replaces it).
#[tauri::command(async)]
pub fn terminal_close(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: TerminalCloseRequest,
) {
    let terminal = sessions(&state).remove(request.id, window.label());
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
    fn only_web_links_open_from_the_terminal() {
        assert_eq!(
            web_link("https://example.com/a?b=1"),
            Some("https://example.com/a?b=1")
        );
        assert_eq!(
            web_link("HTTP://localhost:3000/"),
            Some("HTTP://localhost:3000/")
        );
        for bad in [
            "file:///C:/Windows/notepad.exe",
            "javascript:alert(1)",
            "ms-settings:",
            r"C:\x",
            "https://a b",
            "https://a\u{7}b",
            "https://",
            "",
        ] {
            assert_eq!(web_link(bad), None, "{bad:?}");
        }
        assert!(
            terminal_open_link(TerminalLinkRequest {
                url: "file:///C:/Windows/notepad.exe".into()
            })
            .is_err()
        );
    }

    #[test]
    fn a_terminal_answers_only_the_window_that_opened_it() {
        let mut owned = Owned::default();
        owned.insert(1, "main", "first");
        owned.insert(2, "main-2", "second");
        assert_eq!(owned.get_mut(1, "main").copied(), Some("first"));
        assert_eq!(
            owned.get_mut(1, "main-2"),
            None,
            "another window's terminal"
        );
        assert_eq!(
            owned.remove(2, "main"),
            None,
            "nor closed by another window"
        );
        // A window closed: its terminals go, the other window's stay.
        assert_eq!(owned.remove_window("main"), ["first"]);
        assert_eq!(owned.get_mut(1, "main"), None);
        assert_eq!(owned.get_mut(2, "main-2").copied(), Some("second"));
        // A shell that ended: its terminal goes, whichever window it was in.
        assert_eq!(owned.ended(2), Some("second"));
        assert_eq!(owned.get_mut(2, "main-2"), None);
    }

    #[test]
    fn closing_a_window_asks_about_the_programs_in_its_own_terminals() {
        // Review H10: closing a window that isn't the last ended its programs unasked.
        let mut owned = Owned::default();
        // Whether each terminal runs a program now.
        owned.insert(1, "main", true);
        owned.insert(2, "files-2", false);
        owned.insert(3, "files-2", true);
        let running_in = |window: &str| owned.in_window(window).filter(|runs| **runs).count();
        assert_eq!(running_in("files-2"), 1);
        assert_eq!(running_in("main"), 1);
        assert_eq!(running_in("files-3"), 0);
        // Not the last window: it asks. The last one asks the quit question instead.
        assert!(closing_window_asks(false, 1));
        assert!(!closing_window_asks(true, 1));
        assert!(!closing_window_asks(false, 0));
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
        forward(&output, &ShellState::default(), true, |event| {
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
        forward(&output, &shell, true, |event| {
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

    /// What `forward` sends besides output and the exit, for a shell printing `printed`.
    fn marks_sent(token: Option<&str>, printed: &[u8], standard: bool) -> Vec<TerminalEvent> {
        let (bytes_tx, bytes) = mpsc::channel();
        let (exit_tx, exit) = mpsc::channel();
        bytes_tx.send(printed.to_vec()).unwrap();
        exit_tx.send(Some(0)).unwrap();
        let shell = ShellState::default();
        let sent = Mutex::new(Vec::new());
        let output = Output {
            bytes,
            exit,
            token: token.map(str::to_owned),
        };
        forward(&output, &shell, standard, |event| {
            sent.lock().unwrap().push(event);
            true
        });
        assert!(
            !shell.is_ready() || token.is_some(),
            "only Files' script makes a shell ready"
        );
        sent.into_inner()
            .unwrap()
            .into_iter()
            .filter(|e| !matches!(e, TerminalEvent::Output { .. } | TerminalEvent::Exit { .. }))
            .collect()
    }

    #[test]
    fn a_shell_without_the_script_moves_the_pane_by_its_folder_marks() {
        // Git Bash with a prompt that prints OSC 9;9 (B-33), and OSC 133 around commands.
        let printed = b"\x1b]133;A\x07$ \x1b]9;9;\"C:\\src\"\x07\x1b]133;C\x07";
        let folder = TerminalEvent::Where {
            path: r"C:\src".into(),
            fs: true,
        };
        assert_eq!(marks_sent(None, printed, true), [folder]);
        // `[terminal] marks` off: nothing follows.
        assert_eq!(marks_sent(None, printed, false), []);
        // A shell with Files' script: only its own marks count.
        assert_eq!(marks_sent(Some("t0k"), printed, true), []);
    }
}
