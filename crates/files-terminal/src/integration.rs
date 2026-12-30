//! Starting a shell with Files' integration (DESIGN 7.8): PowerShell reads the script out
//! of shared memory after the person's own profile; nothing is written to any profile.

use std::path::Path;

use files_core::{ErrorCode, IpcError};

use crate::payload::{
    EPOCH_AT, PAYLOAD_AT, PAYLOAD_LEN_AT, PAYLOAD_MAX, Payload, SCRIPT_AT, SCRIPT_LEN_AT,
    random_hex,
};
use crate::session::{Output, Session, ShellChoice, pick_shell};

/// The script PowerShell runs, with the shared memory's layout filled in.
fn integration_script() -> String {
    include_str!("integration.ps1")
        .replace("@@EPOCH_AT@@", &EPOCH_AT.to_string())
        .replace("@@PAYLOAD_LEN_AT@@", &PAYLOAD_LEN_AT.to_string())
        .replace("@@PAYLOAD_MAX@@", &PAYLOAD_MAX.to_string())
        .replace("@@PAYLOAD_AT@@", &PAYLOAD_AT.to_string())
}

/// `-Command`'s text: read the script out of the shared memory `FILES_TERMINAL` names,
/// and dot-source it (DESIGN 7.8's `. ([scriptblock]::Create(<script>))`).
fn bootstrap() -> String {
    format!(
        ". ([scriptblock]::Create([Text.Encoding]::UTF8.GetString((& {{ \
         $m = [IO.MemoryMappedFiles.MemoryMappedFile]::OpenExisting($env:FILES_TERMINAL); \
         try {{ $s = $m.CreateViewStream(); try {{ \
         $h = New-Object byte[] {SCRIPT_AT}; [void]$s.Read($h, 0, {SCRIPT_AT}); \
         $n = [BitConverter]::ToUInt32($h, {SCRIPT_LEN_AT}); \
         $b = New-Object byte[] $n; [void]$s.Read($b, 0, $n); ,$b \
         }} finally {{ $s.Dispose() }} }} finally {{ $m.Dispose() }} }}))))"
    )
}

fn is_powershell(shell: &Path) -> bool {
    let name = shell
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    name == "pwsh.exe" || name == "powershell.exe"
}

/// How a terminal's shell starts (`[terminal]`).
pub struct ShellOptions<'a> {
    pub choice: ShellChoice,
    pub program: Option<&'a Path>,
    /// `person`, `off`, or a full path: the PowerShell history to keep.
    pub history: &'a str,
    /// Run the person's PowerShell profile first, as a terminal does (tests leave it out).
    pub profile: bool,
}

/// The shell in `cwd`; PowerShell with Files' integration (its script in shared memory,
/// the block's name, a fresh token and the history mode in the environment, which the
/// script then clears), any other shell as it is.
pub fn spawn(
    options: &ShellOptions<'_>,
    cwd: &Path,
    cols: u16,
    rows: u16,
) -> Result<(Session, Output), IpcError> {
    let shell = pick_shell(options.choice, options.program)?;
    if !is_powershell(&shell) {
        return Session::start(&shell, &[], &[], cwd, cols, rows);
    }
    let unready = |e: std::io::Error| {
        IpcError::new(
            ErrorCode::Internal,
            "The terminal's shell integration could not be set up.",
        )
        .with_detail(e.to_string())
    };
    let payload = Payload::create(&integration_script()).map_err(unready)?;
    let token = random_hex().map_err(unready)?;
    let mut args = vec!["-NoLogo".to_owned()];
    if !options.profile {
        args.push("-NoProfile".to_owned());
    }
    args.extend(["-NoExit".to_owned(), "-Command".to_owned(), bootstrap()]);
    let env = [
        ("FILES_TERMINAL", payload.name()),
        ("FILES_TERMINAL_TOKEN", token.as_str()),
        ("FILES_TERMINAL_HISTORY", options.history),
    ];
    let (mut session, mut output) = Session::start(&shell, &args, &env, cwd, cols, rows)?;
    session.payload = Some(payload);
    output.token = Some(token);
    Ok((session, output))
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::marks::{Mark, MarkParser, parse_marks};

    /// Text as a person reads it: escape sequences out.
    fn plain(text: &str) -> String {
        let mut out = String::new();
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            if c != '\x1b' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('[') => {
                    for c in chars.by_ref() {
                        if ('\x40'..='\x7e').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    while let Some(c) = chars.next() {
                        if c == '\x07' || (c == '\x1b' && chars.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }

    struct Shell {
        session: Session,
        output: Output,
        token: String,
        parser: MarkParser,
        answered: usize,
        seen: Vec<u8>,
    }

    /// The PowerShells the live tests run in: Windows PowerShell 5.1, always there with
    /// its older PSReadLine, and pwsh when it's installed (final review, ruled).
    fn powershells() -> Vec<ShellChoice> {
        let mut found = vec![ShellChoice::Powershell];
        if pick_shell(ShellChoice::Pwsh, None).is_ok() {
            found.push(ShellChoice::Pwsh);
        }
        found
    }

    impl Shell {
        /// `choice` of PowerShell with the integration, in `cwd`, keeping no history and
        /// running no profile: a test leaves nothing behind outside its temp folder.
        fn start(cwd: &Path, choice: ShellChoice) -> Shell {
            let options = ShellOptions {
                choice,
                program: None,
                history: "off",
                profile: false,
            };
            let (session, output) = spawn(&options, cwd, 100, 30).unwrap();
            let token = output
                .token
                .clone()
                .expect("PowerShell gets the integration");
            Shell {
                session,
                output,
                token,
                parser: MarkParser::default(),
                answered: 0,
                seen: Vec::new(),
            }
        }

        /// The marks and plain text that arrive within `seconds`, or until `done` says so.
        /// It answers the console's cursor question, as a terminal does.
        fn read(
            &mut self,
            seconds: u64,
            done: impl Fn(&[Mark], &str) -> bool,
        ) -> (Vec<Mark>, String) {
            let end = Instant::now() + Duration::from_secs(seconds);
            let mut marks = Vec::new();
            let start = self.seen.len();
            while Instant::now() < end {
                let Ok(chunk) = self.output.bytes.recv_timeout(Duration::from_millis(100)) else {
                    continue;
                };
                marks.extend(parse_marks(&chunk, &self.token, &mut self.parser));
                self.seen.extend(chunk);
                let all = String::from_utf8_lossy(&self.seen).into_owned();
                while self.answered < all.matches("\x1b[6n").count() {
                    self.session.write(b"\x1b[1;1R").unwrap();
                    self.answered += 1;
                }
                let text = plain(&String::from_utf8_lossy(&self.seen[start..]));
                if done(&marks, &text) {
                    return (marks, text);
                }
            }
            let text = plain(&String::from_utf8_lossy(&self.seen[start..]));
            (marks, text)
        }

        fn wait_for_prompt(&mut self) -> Vec<Mark> {
            let (marks, text) = self.read(40, |m, _| m.contains(&Mark::Prompt));
            assert!(
                marks.contains(&Mark::Prompt),
                "no prompt: {marks:?} {text:?}"
            );
            marks
        }
    }

    #[test]
    fn the_script_is_filled_in_and_the_command_line_holds_no_quotes() {
        let script = integration_script();
        assert!(!script.contains("@@"), "every placeholder filled");
        assert!(script.len() <= crate::payload::SCRIPT_MAX);
        assert!(script.is_ascii());
        // Windows' command-line quoting must leave the -Command text whole.
        assert!(!bootstrap().contains('"'));
        assert!(bootstrap().starts_with(". ([scriptblock]::Create("));
    }

    #[test]
    fn run_is_refused_when_buffer_not_empty() {
        for choice in powershells() {
            run_is_refused_in(choice);
        }
    }

    fn run_is_refused_in(choice: ShellChoice) {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("sub")).unwrap();
        let mut shell = Shell::start(d.path(), choice);
        let first = shell.wait_for_prompt();
        assert!(first.contains(&Mark::Ready(true)), "{choice:?}: {first:?}");
        let home = d.path().canonicalize().unwrap();
        let home = home.display().to_string();
        let home = home.strip_prefix(r"\\?\").unwrap_or(&home).to_owned();
        assert!(
            first
                .iter()
                .any(|m| matches!(m, Mark::WhereFs(p) if p.eq_ignore_ascii_case(&home))),
            "{first:?}"
        );
        // Something typed: a line Files asks to run is refused, and stays unrun.
        shell.session.write(b"abc").unwrap();
        std::thread::sleep(Duration::from_millis(500));
        shell.session.run_line("echo s08-refused").unwrap();
        let (marks, _) = shell.read(15, |m, _| m.iter().any(|m| matches!(m, Mark::Refused(_))));
        assert!(
            marks.contains(&Mark::Refused("echo s08-refused".into())),
            "{marks:?}"
        );
        // Going to a folder keeps the typed line where it was.
        let sub = format!(r"{home}\sub");
        shell.session.go_to(&sub).unwrap();
        let (marks, _) = shell.read(15, |m, _| m.contains(&Mark::Prompt));
        assert!(marks.contains(&Mark::Went(sub.clone())), "{marks:?}");
        assert!(marks.contains(&Mark::Line("abc".into(), 3)), "{marks:?}");
        assert!(marks.contains(&Mark::WhereFs(sub.clone())), "{marks:?}");
        // With nothing typed, the line runs.
        shell.session.write(b"\x7f\x7f\x7f").unwrap();
        std::thread::sleep(Duration::from_millis(500));
        shell.session.run_line("echo s08-ran").unwrap();
        // Until the command's own output, not the line echoed as it ran: ConPTY paints text
        // on its own frames while marks pass straight through, so on a loaded machine the
        // prompt's mark can arrive before the output is painted.
        let (marks, text) = shell.read(15, |m, t| {
            m.contains(&Mark::Prompt) && t.lines().any(|l| l.trim() == "s08-ran")
        });
        assert!(
            marks.contains(&Mark::Ran("echo s08-ran".into())),
            "{marks:?}"
        );
        assert!(marks.contains(&Mark::Run), "{marks:?}");
        assert!(text.lines().any(|l| l.trim() == "s08-ran"), "{text:?}");
        shell.session.kill();
    }

    #[test]
    fn env_vars_are_gone_inside_the_shell() {
        for choice in powershells() {
            env_vars_are_gone_in(choice);
        }
    }

    fn env_vars_are_gone_in(choice: ShellChoice) {
        let d = tempfile::tempdir().unwrap();
        let mut shell = Shell::start(d.path(), choice);
        shell.wait_for_prompt();
        shell
            .session
            .write(b"Write-Output \"env=[$env:FILES_TERMINAL$env:FILES_TERMINAL_TOKEN$env:FILES_TERMINAL_HISTORY]\"\r")
            .unwrap();
        let (_, text) = shell.read(15, |_, t| t.contains("env=[]"));
        assert!(text.contains("env=[]"), "{text:?}");
        // A program started from the shell doesn't get them either.
        shell
            .session
            .write(b"cmd /c echo child=[%FILES_TERMINAL%][%FILES_TERMINAL_TOKEN%]\r")
            .unwrap();
        let wanted = "child=[%FILES_TERMINAL%][%FILES_TERMINAL_TOKEN%]";
        let (_, text) = shell.read(15, |_, t| t.lines().any(|l| l.trim() == wanted));
        assert!(text.lines().any(|l| l.trim() == wanted), "{text:?}");
        shell.session.kill();
    }
}
