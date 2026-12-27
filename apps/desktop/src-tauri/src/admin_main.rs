//! The elevated helper, `files.exe --files-admin --pipe <name> --parent <pid>` (DESIGN
//! §7.4, D-17): it checks the pipe belongs to the Files process that started it, then does
//! the file operations it is asked, until that process lets go of the pipe.

use files_ipc::{is_admin_pipe, read_frame, reply_to, sid_hash, verify_server, write_frame};

/// Exit codes (DESIGN §7.1).
const BAD_ARGUMENTS: i32 = 2;
const NOT_VERIFIED: i32 = 6;

/// Runs the helper from its command line: the exit code.
pub fn run_admin_helper() -> i32 {
    let args: Vec<String> = std::env::args().skip(2).collect();
    let value = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|at| args.get(at + 1))
    };
    let parent = value("--parent").and_then(|p| p.parse::<u32>().ok());
    let (Some(pipe), Some(parent)) = (value("--pipe"), parent) else {
        return BAD_ARGUMENTS;
    };
    // Before anything: junctions a program running as you planted aren't followed by an
    // administrator's rights (DESIGN §7.4). A Windows without the policy keeps the path
    // checks alone; one that fails to set it isn't trusted to go on.
    if files_win::enforce_redirection_trust().is_err() {
        return NOT_VERIFIED;
    }
    serve_helper(pipe, parent)
}

/// Connects to `pipe`, checks its server is `parent` running this program, and answers it
/// until the pipe closes (main exited, or admin mode ended): the exit code.
pub fn serve_helper(pipe: &str, parent: u32) -> i32 {
    let Ok(sid) = files_win::user_sid() else {
        return NOT_VERIFIED;
    };
    // Only this user's helper pipes: a name from anywhere else isn't followed.
    if !is_admin_pipe(pipe, &sid_hash(&sid)) {
        return BAD_ARGUMENTS;
    }
    let Ok(mut stream) = files_win::pipe_client(pipe) else {
        return NOT_VERIFIED;
    };
    if verify_server(&stream, parent).is_err() {
        return NOT_VERIFIED;
    }
    // Recycling goes through the shell, which needs a COM apartment on this thread.
    let _com = files_win::ComApartment::enter();
    loop {
        let Ok(message) = read_frame(&mut stream) else {
            return 0;
        };
        let reply = reply_to(&message, files_jobs::perform);
        if write_frame(&mut stream, &reply).is_err() {
            return 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use files_ipc::{AdminRequest, admin_path, pipe_name, read_reply, request_message};
    use std::thread;

    /// A helper pipe for this user, its nonce made of the process id and `tag` (hex).
    fn helper_pipe(tag: &str) -> (String, files_win::PipeListener) {
        let sid = files_win::user_sid().unwrap();
        let role = format!("admin-{:x}{tag}", std::process::id());
        let name = pipe_name(&role, &sid_hash(&sid));
        let listener = files_win::pipe_server(&name).unwrap();
        (name, listener)
    }

    #[test]
    fn the_helper_serves_the_process_that_started_it_until_it_lets_go() {
        let place = tempfile::tempdir().unwrap();
        let (name, listener) = helper_pipe("a1");
        let helper_name = name.clone();
        let helper = thread::spawn(move || serve_helper(&helper_name, std::process::id()));
        // The test plays main without UAC: the same checks, elevation aside.
        let mut pipe =
            files_jobs::accept_helper(listener, &name, std::process::id(), || false, false)
                .unwrap();
        let folder = place.path().join("made");
        let request = AdminRequest::MakeFolder {
            path: admin_path(&folder),
        };
        write_frame(&mut pipe, &request_message(1, &request)).unwrap();
        let reply = read_frame(&mut pipe).unwrap();
        assert_eq!(reply.id, 1);
        read_reply(reply).unwrap();
        assert!(folder.is_dir());
        drop(pipe);
        assert_eq!(helper.join().unwrap(), 0);
    }

    #[test]
    fn the_helper_refuses_a_pipe_that_is_not_its_parents() {
        let (name, listener) = helper_pipe("b2");
        let helper_name = name.clone();
        let helper = thread::spawn(move || serve_helper(&helper_name, std::process::id() + 1));
        let _server = listener.accept().unwrap();
        assert_eq!(helper.join().unwrap(), NOT_VERIFIED);
    }

    #[test]
    fn the_helper_follows_no_other_pipe() {
        assert_eq!(
            serve_helper(r"\\.\pipe\somewhere-else", std::process::id()),
            BAD_ARGUMENTS
        );
    }
}
