//! A shell in a pseudo-console (ConPTY, through portable-pty).

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::thread;

use files_core::{ErrorCode, IpcError};
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};

use crate::payload::Payload;

/// Which shell a terminal runs (`[terminal] shell`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellChoice {
    /// The first found of pwsh, powershell and cmd.
    Auto,
    Pwsh,
    Powershell,
    Cmd,
}

impl ShellChoice {
    /// The programs this choice runs, in the order tried.
    fn programs(self) -> &'static [&'static str] {
        match self {
            Self::Auto => &["pwsh.exe", "powershell.exe", "cmd.exe"],
            Self::Pwsh => &["pwsh.exe"],
            Self::Powershell => &["powershell.exe"],
            Self::Cmd => &["cmd.exe"],
        }
    }
}

/// The first folder on PATH that holds `name`.
fn on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|folder| folder.join(name))
        .find(|candidate| candidate.is_file())
}

/// The program `choice` names, found on PATH; `program`, a full path, wins when given.
pub fn pick_shell(choice: ShellChoice, program: Option<&Path>) -> Result<PathBuf, IpcError> {
    if let Some(program) = program {
        return if program.is_absolute() && program.is_file() {
            Ok(program.to_path_buf())
        } else {
            Err(IpcError::new(
                ErrorCode::NotFound,
                format!(
                    "The terminal's program “{}” isn't there (Settings, Terminal).",
                    program.display()
                ),
            ))
        };
    }
    let names = choice.programs();
    names.iter().find_map(|name| on_path(name)).ok_or_else(|| {
        IpcError::new(
            ErrorCode::NotFound,
            format!(
                "{} isn't on PATH: choose another shell, or give its full path (Settings, Terminal).",
                names.join(", ")
            ),
        )
    })
}

/// What a session prints, and its exit code once the shell ends (None when Windows
/// couldn't tell). `token` is the mark token of a shell with Files' integration.
pub struct Output {
    pub bytes: Receiver<Vec<u8>>,
    pub exit: Receiver<Option<u32>>,
    pub token: Option<String>,
}

/// A running shell: what is typed goes in, its size can change, it can be stopped.
pub struct Session {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    /// The integration's shared memory, for a shell that has it.
    pub(crate) payload: Option<Payload>,
}

impl Drop for Session {
    /// A session let go ends its shell: none is left running unseen.
    fn drop(&mut self) {
        self.kill();
    }
}

/// Ctrl+Alt+Shift+F23 and F24, pressed and let go, as win32-input-mode keys (which
/// ConPTY takes whole): virtual key, scan code, no character, down or up, the control
/// keys (Alt 0x2, Ctrl 0x8, Shift 0x10), one repeat.
const F23: &str = "\x1b[134;110;0;1;26;1_\x1b[134;110;0;0;26;1_";
const F24: &str = "\x1b[135;118;0;1;26;1_\x1b[135;118;0;0;26;1_";

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        rows: rows.max(1),
        cols: cols.max(1),
        pixel_width: 0,
        pixel_height: 0,
    }
}

fn failed(message: &str, e: impl std::fmt::Display) -> IpcError {
    IpcError::new(ErrorCode::Internal, message).with_detail(e.to_string())
}

impl Session {
    /// Starts `program` with `args` and `env` set in `cwd`, in a pseudo-console of
    /// `cols` by `rows`. What it prints arrives on the output's `bytes`, its end on `exit`.
    pub fn start(
        program: &Path,
        args: &[String],
        env: &[(&str, &str)],
        cwd: &Path,
        cols: u16,
        rows: u16,
    ) -> Result<(Session, Output), IpcError> {
        let pair = native_pty_system()
            .openpty(size(cols, rows))
            .map_err(|e| failed("The pseudo-console could not be made.", e))?;
        let mut command = CommandBuilder::new(program);
        command.args(args);
        for (key, value) in env {
            command.env(key, value);
        }
        command.cwd(cwd);
        let mut child = pair.slave.spawn_command(command).map_err(|e| {
            failed(
                &format!("The shell “{}” didn't start.", program.display()),
                e,
            )
        })?;
        // The console's other end stays with the shell alone.
        drop(pair.slave);
        let killer = child.clone_killer();
        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| failed("The terminal's output could not be read.", e))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|e| failed("the shell is not taking what is typed", e))?;
        let (bytes_tx, bytes) = mpsc::channel();
        thread::Builder::new()
            .name("terminal-output".into())
            .spawn(move || {
                let mut buffer = [0u8; 16 << 10];
                // Until the console closes; reading also keeps ConPTY from stalling.
                while let Ok(n @ 1..) = reader.read(&mut buffer) {
                    if bytes_tx.send(buffer[..n].to_vec()).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| failed("The terminal's output could not be read.", e))?;
        let (exit_tx, exit) = mpsc::channel();
        thread::Builder::new()
            .name("terminal-wait".into())
            .spawn(move || {
                let code = child.wait().ok().map(|status| status.exit_code());
                let _ = exit_tx.send(code);
            })
            .map_err(|e| failed("The shell couldn't be watched.", e))?;
        let session = Session {
            master: pair.master,
            writer,
            killer,
            payload: None,
        };
        let output = Output {
            bytes,
            exit,
            token: None,
        };
        Ok((session, output))
    }

    /// Ctrl+Alt+Shift+F23: the integration script runs `line`, but only when nothing is
    /// typed (else it answers `refused`).
    pub fn run_line(&mut self, line: &str) -> Result<(), IpcError> {
        self.chord(line, F23)
    }

    /// Ctrl+Alt+Shift+F24: the integration script goes to `folder`, keeping the typed
    /// line and the cursor in it.
    pub fn go_to(&mut self, folder: &str) -> Result<(), IpcError> {
        self.chord(folder, F24)
    }

    fn chord(&mut self, text: &str, keys: &str) -> Result<(), IpcError> {
        let refused = || {
            IpcError::new(
                ErrorCode::Unsupported,
                "the shell is not taking what is typed",
            )
        };
        let payload = self.payload.as_mut().ok_or_else(refused)?;
        payload
            .write(text)
            .map_err(|e| failed("the shell is not taking what is typed", e))?;
        self.write(keys.as_bytes())
    }

    /// Types `bytes` into the shell.
    pub fn write(&mut self, bytes: &[u8]) -> Result<(), IpcError> {
        self.writer
            .write_all(bytes)
            .and_then(|()| self.writer.flush())
            .map_err(|e| failed("the shell is not taking what is typed", e))
    }

    /// The console's new size, in characters.
    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), IpcError> {
        self.master
            .resize(size(cols, rows))
            .map_err(|e| failed("the pseudo-console could not be resized", e))
    }

    /// Ends the shell (and what it runs in the console).
    pub fn kill(&mut self) {
        if let Err(e) = self.killer.kill() {
            // Already gone is the usual reason: nothing to stop.
            let _ = e;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    const SHELLS: [&str; 3] = ["pwsh.exe", "powershell.exe", "cmd.exe"];

    /// What `output` prints within `seconds`, or until `enough` says so. It answers the
    /// console's cursor question (`ESC [6n`) as a terminal does: ConPTY waits for it.
    fn read_until(
        session: &mut Session,
        output: &Output,
        seconds: u64,
        enough: impl Fn(&str) -> bool,
    ) -> String {
        let end = Instant::now() + Duration::from_secs(seconds);
        let mut seen = Vec::new();
        let mut answered = 0;
        while Instant::now() < end {
            if let Ok(chunk) = output.bytes.recv_timeout(Duration::from_millis(100)) {
                seen.extend(chunk);
                let text = String::from_utf8_lossy(&seen).into_owned();
                let asked = text.matches("\x1b[6n").count();
                while answered < asked {
                    session.write(b"\x1b[1;1R").unwrap();
                    answered += 1;
                }
                if enough(&text) {
                    break;
                }
            }
        }
        String::from_utf8_lossy(&seen).into_owned()
    }

    fn cmd() -> PathBuf {
        pick_shell(ShellChoice::Cmd, None).expect("cmd.exe is on PATH")
    }

    #[test]
    fn auto_picks_an_installed_shell() {
        let shell = pick_shell(ShellChoice::Auto, None).unwrap();
        let name = shell.file_name().unwrap().to_string_lossy().to_lowercase();
        assert!(SHELLS.contains(&name.as_str()), "{}", shell.display());
        assert!(shell.is_file());
        // A program that isn't there is told by its path, whatever the choice.
        let gone = Path::new(r"C:\no-such-folder\shell.exe");
        let error = pick_shell(ShellChoice::Cmd, Some(gone)).unwrap_err();
        assert!(
            error.message.contains(r"C:\no-such-folder\shell.exe"),
            "{}",
            error.message
        );
    }

    #[test]
    fn echo_round_trips() {
        let d = tempfile::tempdir().unwrap();
        let args = ["/c".to_owned(), "echo hi".to_owned()];
        let (mut session, output) = Session::start(&cmd(), &args, &[], d.path(), 80, 24).unwrap();
        let seen = read_until(&mut session, &output, 15, |text| text.contains("hi"));
        assert!(seen.contains("hi"), "{seen:?}");
        let code = output.exit.recv_timeout(Duration::from_secs(15)).unwrap();
        assert_eq!(code, Some(0));
    }

    #[test]
    fn resize_does_not_error() {
        let d = tempfile::tempdir().unwrap();
        let (mut session, output) =
            Session::start(&cmd(), &["/k".to_owned()], &[], d.path(), 80, 24).unwrap();
        // Typed text reaches the shell: it answers in the temp folder.
        session.write(b"cd\r").unwrap();
        let folder = d.path().display().to_string();
        let tail = folder.rsplit('\\').next().unwrap().to_owned();
        let seen = read_until(&mut session, &output, 15, |text| text.contains(&tail));
        assert!(seen.contains(&tail), "{seen:?}");
        session.resize(100, 30).unwrap();
        session.resize(40, 10).unwrap();
        session.kill();
        assert!(output.exit.recv_timeout(Duration::from_secs(15)).is_ok());
    }
}
