//! Who may sit at the other end of the elevated helper's pipe (DESIGN §7.4, D-17): the
//! helper takes only the Files process that started it, and that process takes only the
//! elevated helper it started, both running the same program file.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

/// Why the other end of a pipe was refused.
#[derive(Debug, thiserror::Error)]
pub enum IdentityError {
    #[error("the other end is process {found}, not {expected}")]
    WrongProcess { expected: u32, found: u32 },
    #[error("the other end runs {}, not this program", found.display())]
    WrongProgram { found: PathBuf },
    #[error("the other end isn't elevated")]
    NotElevated,
    #[error("the other end couldn't be checked: {0}")]
    Unchecked(#[from] io::Error),
}

/// `C:\x` for `\\?\C:\x`, `\\server\share` for `\\?\UNC\server\share`, lower-cased.
fn plain(path: &Path) -> String {
    let text = path.to_string_lossy();
    let text = match text.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned(),
    };
    text.to_lowercase()
}

/// The same program file: Windows paths, compared without `\\?\` and case.
pub fn same_program(a: &Path, b: &Path) -> bool {
    plain(a) == plain(b)
}

/// The rules both ends apply, over facts the caller found: the process is the one
/// expected, and it runs this program.
pub fn check_peer(
    found_pid: u32,
    expected_pid: u32,
    peer_exe: &Path,
    own_exe: &Path,
) -> Result<(), IdentityError> {
    if found_pid != expected_pid {
        return Err(IdentityError::WrongProcess {
            expected: expected_pid,
            found: found_pid,
        });
    }
    if !same_program(peer_exe, own_exe) {
        return Err(IdentityError::WrongProgram {
            found: peer_exe.to_path_buf(),
        });
    }
    Ok(())
}

/// Whether the process `found`, at the other end, is `expected` running this program.
fn check_process(found: u32, expected: u32) -> Result<(), IdentityError> {
    // A wrong process is refused before anything about it is opened.
    if found != expected {
        return Err(IdentityError::WrongProcess { expected, found });
    }
    let own = files_win::image_path(std::process::id())?;
    check_peer(found, expected, &files_win::image_path(found)?, &own)
}

/// The pipe's server, when it runs as this user. A pipe Files made keeps other accounts
/// out by its DACL, but another account could make one by the same name first.
pub fn same_user_server(pipe: &File) -> io::Result<u32> {
    let pid = files_win::pipe_server_pid(pipe)?;
    if files_win::process_user_sid(pid)? == files_win::user_sid()? {
        Ok(pid)
    } else {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "another account's program holds Files' pipe",
        ))
    }
}

/// The helper's check (step 2): the pipe's server is `parent`, running this program.
pub fn verify_server(pipe: &File, parent: u32) -> Result<(), IdentityError> {
    check_process(files_win::pipe_server_pid(pipe)?, parent)
}

/// Main's check (step 3): the client is `child`, running this program, elevated.
pub fn verify_client(pipe: &File, child: u32, require_elevated: bool) -> Result<(), IdentityError> {
    let found = files_win::pipe_client_pid(pipe)?;
    check_process(found, child)?;
    if require_elevated && !files_win::is_elevated(found)? {
        return Err(IdentityError::NotElevated);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    fn unique_name(test: &str) -> String {
        format!(
            r"\\.\pipe\io.github.thejaydenproject.files.test-{test}-{}",
            std::process::id()
        )
    }

    #[test]
    fn helper_rejects_a_server_with_the_wrong_pid() {
        let name = unique_name("server");
        let listener = files_win::pipe_server(&name).unwrap();
        let helper = thread::spawn(move || {
            let pipe = files_win::pipe_client(&name).unwrap();
            let wrong = verify_server(&pipe, std::process::id() + 1);
            let right = verify_server(&pipe, std::process::id());
            (wrong, right)
        });
        let _server = listener.accept().unwrap();
        let (wrong, right) = helper.join().unwrap();
        assert!(
            matches!(wrong, Err(IdentityError::WrongProcess { .. })),
            "{wrong:?}"
        );
        assert!(right.is_ok(), "{right:?}");
    }

    #[test]
    fn main_rejects_a_client_it_did_not_start() {
        let name = unique_name("client");
        let listener = files_win::pipe_server(&name).unwrap();
        let client = thread::spawn(move || files_win::pipe_client(&name).unwrap());
        let server = listener.accept().unwrap();
        let _client = client.join().unwrap();
        let wrong = verify_client(&server, std::process::id() + 1, false);
        assert!(
            matches!(wrong, Err(IdentityError::WrongProcess { .. })),
            "{wrong:?}"
        );
        assert!(verify_client(&server, std::process::id(), false).is_ok());
    }

    #[test]
    fn another_program_is_refused() {
        let own = Path::new(r"C:\Apps\Files\files.exe");
        assert!(check_peer(7, 7, Path::new(r"\\?\c:\apps\files\FILES.EXE"), own).is_ok());
        assert!(matches!(
            check_peer(7, 7, Path::new(r"C:\Temp\files.exe"), own),
            Err(IdentityError::WrongProgram { .. })
        ));
        assert!(matches!(
            check_peer(8, 7, own, own),
            Err(IdentityError::WrongProcess { .. })
        ));
    }
}
