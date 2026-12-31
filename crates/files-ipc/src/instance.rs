//! One Files at a time (DESIGN §7.3): the first launch holds a named mutex and serves a
//! pipe; a later launch hands its work over that pipe and exits.

use std::fs::File;
use std::io;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use files_win::NamedMutex;

use crate::frame::{Message, VERSION, read_frame, write_frame};
use crate::launch::LaunchRequest;
use crate::names::{pipe_name, sid_hash};

/// ERROR_FILE_NOT_FOUND and ERROR_PIPE_BUSY: the running instance is between two
/// launches, or still starting, so a later launch tries again.
const NOT_READY_ERRORS: [i32; 2] = [2, 231];

/// The first launch, or a later one.
pub enum Instance {
    Primary(PrimaryGuard),
    Secondary(SecondaryLink),
}

/// Holds the instance's name while the first launch runs.
pub struct PrimaryGuard {
    _mutex: NamedMutex,
    pipe: String,
}

/// A later launch's way to the running instance.
pub struct SecondaryLink {
    pipe: String,
}

/// Why a later launch couldn't hand its work over.
#[derive(Debug, thiserror::Error)]
pub enum ForwardError {
    /// DESIGN §7.1 exit code 3.
    #[error("The running Files didn't answer within {} s.", .0.as_secs())]
    NoAnswer(Duration),
    /// The running Files took the launch's message but not its work: too many launches
    /// already wait for its window (13A second round, Y8).
    #[error(
        "The running Files has too many launches waiting for its window. Try again once it has caught up."
    )]
    Busy,
    #[error("The running Files couldn't be reached: {0}")]
    Io(#[from] io::Error),
}

/// Takes the instance `role` names (`main` for the default data folder): Primary for the
/// first launch, Secondary while another holds it.
pub fn acquire(role: &str) -> io::Result<Instance> {
    let pipe = pipe_name(role, &sid_hash(&files_win::user_sid()?));
    let (mutex, existed) =
        files_win::create_named_mutex(&format!(r"Local\io.github.thejaydenproject.files.{role}"))?;
    if existed {
        // A later launch lets go at once, or the name would outlive the running instance.
        drop(mutex);
        return Ok(Instance::Secondary(SecondaryLink { pipe }));
    }
    Ok(Instance::Primary(PrimaryGuard {
        _mutex: mutex,
        pipe,
    }))
}

impl PrimaryGuard {
    /// Answers later launches on a thread of its own: each `admit` takes is acknowledged
    /// at once, then handed to `on_launch`; one it doesn't is answered "busy" and left
    /// (13A second round, Y8). Err when another program holds the pipe's name.
    pub fn serve(
        &self,
        admit: impl Fn(&LaunchRequest) -> bool + Send + 'static,
        on_launch: impl Fn(LaunchRequest) + Send + 'static,
    ) -> io::Result<()> {
        let pipe = self.pipe.clone();
        let mut listener = first_listener(&pipe)?;
        thread::spawn(move || {
            loop {
                if let Ok(mut client) = listener.accept()
                    && let Some(request) = answer(&mut client, &admit)
                {
                    on_launch(request);
                }
                // One instance at a time: the next is made once this one has closed.
                listener = listen_again(&pipe);
            }
        });
        Ok(())
    }
}

/// ERROR_ACCESS_DENIED and ERROR_PIPE_BUSY: the pipe's name is still held, as by a copy
/// that was switched away from and is quitting.
const HELD_ERRORS: [i32; 2] = [5, 231];
/// How long the first instance waits for a held name to free.
const NAME_FREES_WITHIN: Duration = Duration::from_secs(2);

/// The next listener, once the last one's gone. It keeps trying, a little less often each
/// time, for as long as it takes: the serving must never end while Files runs, and a
/// program holding the name meanwhile gets no answer (clients check who serves).
pub fn listen_again(pipe: &str) -> files_win::PipeListener {
    let mut wait = Duration::from_millis(10);
    loop {
        if let Ok(listener) = files_win::pipe_server(pipe) {
            return listener;
        }
        thread::sleep(wait);
        wait = (wait * 2).min(Duration::from_secs(1));
    }
}

/// The pipe's first listener, once its name is free.
fn first_listener(pipe: &str) -> io::Result<files_win::PipeListener> {
    let deadline = Instant::now() + NAME_FREES_WITHIN;
    loop {
        match files_win::pipe_server(pipe) {
            Err(e)
                if HELD_ERRORS.contains(&e.raw_os_error().unwrap_or(0))
                    && Instant::now() < deadline =>
            {
                thread::sleep(Duration::from_millis(50));
            }
            made => return made,
        }
    }
}

/// Reads one launch and acknowledges it when `admit` takes it, "busy" when it doesn't;
/// an unknown kind gets an error reply (§7.3).
fn answer(client: &mut File, admit: &dyn Fn(&LaunchRequest) -> bool) -> Option<LaunchRequest> {
    let message = read_frame(client).ok()?;
    let request = (message.kind == "launch")
        .then(|| serde_json::from_value::<LaunchRequest>(message.body))
        .and_then(Result::ok);
    let (kind, taken) = match request {
        Some(request) if admit(&request) => ("launched", Some(request)),
        Some(_) => ("busy", None),
        None => ("error", None),
    };
    let reply = Message {
        v: VERSION,
        id: message.id,
        kind: kind.to_owned(),
        body: serde_json::Value::Null,
    };
    write_frame(client, &reply).ok()?;
    taken
}

impl SecondaryLink {
    /// Hands `request` to the running instance, waiting at most `timeout` for it to answer.
    pub fn forward(&self, request: &LaunchRequest, timeout: Duration) -> Result<(), ForwardError> {
        let message = Message {
            v: VERSION,
            id: 1,
            kind: "launch".to_owned(),
            body: serde_json::to_value(request).map_err(io::Error::other)?,
        };
        let (pipe, deadline) = (self.pipe.clone(), Instant::now() + timeout);
        let (done, hear) = mpsc::channel();
        // A pipe read can't time out, so the exchange runs aside and is waited for here.
        thread::spawn(move || {
            let _ = done.send(exchange(&pipe, &message, deadline));
        });
        hear.recv_timeout(timeout)
            .unwrap_or(Err(ForwardError::NoAnswer(timeout)))
    }
}

fn exchange(pipe: &str, message: &Message, deadline: Instant) -> Result<(), ForwardError> {
    let mut server = loop {
        match files_win::pipe_client(pipe) {
            Ok(server) => break server,
            Err(e) if NOT_READY_ERRORS.contains(&e.raw_os_error().unwrap_or(0)) => {
                if Instant::now() >= deadline {
                    return Err(ForwardError::NoAnswer(Duration::ZERO));
                }
                thread::sleep(Duration::from_millis(20));
            }
            Err(e) => return Err(e.into()),
        }
    };
    // Only to a Files running as this user; then the launch came from you, so its window
    // may come to the front in the running one.
    let pid = crate::same_user_server(&server)?;
    files_win::allow_set_foreground(pid);
    write_frame(&mut server, message)?;
    match read_frame(&mut server)?.kind.as_str() {
        "launched" => Ok(()),
        "busy" => Err(ForwardError::Busy),
        kind => Err(io::Error::other(format!("it answered “{kind}”")).into()),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    fn request() -> LaunchRequest {
        LaunchRequest {
            args: vec![r"D:\photos".to_owned()],
            cwd: r"C:\Users\me".to_owned(),
            exe_path: r"C:\Apps\Files\files.exe".to_owned(),
            version: "0.4.0".to_owned(),
        }
    }

    #[test]
    fn second_acquire_is_secondary_and_forwards() {
        let role = format!("test-instance-{}", std::process::id());
        let Instance::Primary(primary) = acquire(&role).unwrap() else {
            panic!("the first launch is the primary");
        };
        let (heard, hear) = mpsc::channel();
        primary
            .serve(
                |_| true,
                move |request| {
                    let _ = heard.send(request);
                },
            )
            .unwrap();
        let Instance::Secondary(link) = acquire(&role).unwrap() else {
            panic!("a later launch is secondary");
        };
        link.forward(&request(), Duration::from_secs(5)).unwrap();
        assert_eq!(
            hear.recv_timeout(Duration::from_secs(5)).unwrap(),
            request(),
            "the primary's handler got the launch"
        );
    }

    #[test]
    fn a_launch_the_running_files_cant_take_now_is_told_so() {
        // 13A second round, Y8: too many launches wait for its window; this one is
        // answered "busy" and never reaches the handler.
        let role = format!("test-busy-{}", std::process::id());
        let Instance::Primary(primary) = acquire(&role).unwrap() else {
            panic!("the first launch is the primary");
        };
        let (heard, hear) = mpsc::channel();
        primary
            .serve(
                |_| false,
                move |request| {
                    let _ = heard.send(request);
                },
            )
            .unwrap();
        let link = SecondaryLink {
            pipe: primary.pipe.clone(),
        };
        let given = link.forward(&request(), Duration::from_secs(5));
        assert!(matches!(given, Err(ForwardError::Busy)), "{given:?}");
        assert!(hear.recv_timeout(Duration::from_millis(300)).is_err());
    }

    #[test]
    fn a_launch_that_lingers_after_its_answer_doesnt_stop_the_serving() {
        // The launch closes its end only after reading the answer: the serving thread,
        // making the next listener at once, can find the name still held.
        let role = format!("test-linger-{}", std::process::id());
        let Instance::Primary(primary) = acquire(&role).unwrap() else {
            panic!("the first launch is the primary");
        };
        let (heard, hear) = mpsc::channel();
        primary
            .serve(
                |_| true,
                move |request| {
                    let _ = heard.send(request);
                },
            )
            .unwrap();
        let mut first = files_win::pipe_client(&primary.pipe).unwrap();
        let launch = Message {
            v: VERSION,
            id: 1,
            kind: "launch".to_owned(),
            body: serde_json::to_value(request()).unwrap(),
        };
        write_frame(&mut first, &launch).unwrap();
        assert_eq!(read_frame(&mut first).unwrap().kind, "launched");
        thread::sleep(Duration::from_millis(300));
        drop(first);
        let link = SecondaryLink {
            pipe: primary.pipe.clone(),
        };
        link.forward(&request(), Duration::from_secs(5))
            .expect("the second launch is answered");
        assert_eq!(
            hear.recv_timeout(Duration::from_secs(5)).unwrap(),
            request()
        );
        assert_eq!(
            hear.recv_timeout(Duration::from_secs(5)).unwrap(),
            request()
        );
    }

    #[test]
    fn serving_never_gives_up_while_the_name_is_held() {
        let pipe = format!(
            r"\\.\pipe\io.github.thejaydenproject.files.test-held-{}",
            std::process::id()
        );
        let held = files_win::pipe_server(&pipe).unwrap();
        // Longer than a first start waits: the serving thread keeps trying.
        let letting_go = thread::spawn(move || {
            thread::sleep(Duration::from_millis(2500));
            drop(held);
        });
        let listener = listen_again(&pipe);
        letting_go.join().unwrap();
        drop(listener);
    }

    #[test]
    fn serving_waits_briefly_for_the_name_to_free() {
        // After Switch, the copy that quit still holds the pipe for a moment.
        let role = format!("test-handover-{}", std::process::id());
        let Instance::Primary(primary) = acquire(&role).unwrap() else {
            panic!("the first launch is the primary");
        };
        let held = files_win::pipe_server(&primary.pipe).unwrap();
        let letting_go = thread::spawn(move || {
            thread::sleep(Duration::from_millis(300));
            drop(held);
        });
        primary.serve(|_| true, |_| {}).unwrap();
        letting_go.join().unwrap();
    }

    #[test]
    fn a_launch_nobody_answers_gives_no_answer() {
        let link = SecondaryLink {
            pipe: format!(
                r"\\.\pipe\io.github.thejaydenproject.files.test-nobody-{}",
                std::process::id()
            ),
        };
        let given = link.forward(&request(), Duration::from_millis(300));
        assert!(matches!(given, Err(ForwardError::NoAnswer(_))), "{given:?}");
    }
}
