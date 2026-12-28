//! One end of a pipe both sides write to whenever they like (DESIGN §7.3: main and the
//! resident helper). Windows lets one synchronous call at a time use a pipe handle, so a
//! read left waiting would hold up every write on that end; this end reads only what has
//! already arrived, looking every 20 ms.

use std::fs::File;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use crate::frame::{Message, read_frame, write_frame};

/// How often an end looks for what has arrived.
const LOOK_EVERY: Duration = Duration::from_millis(20);

/// One end of a pipe: messages go out with `send`, and arrive on a thread of its own.
/// Every copy shares the one pipe; `close` closes it for all of them.
#[derive(Clone)]
pub struct Peer {
    pipe: Arc<Mutex<Option<File>>>,
    closed: Arc<AtomicBool>,
}

fn lock(pipe: &Mutex<Option<File>>) -> MutexGuard<'_, Option<File>> {
    pipe.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Peer {
    /// Starts reading `pipe`: each message goes to `on_message`, with this end to answer
    /// on; `on_closed` runs once the other end has gone.
    pub fn start(
        pipe: File,
        mut on_message: impl FnMut(&Peer, Message) + Send + 'static,
        on_closed: impl FnOnce() + Send + 'static,
    ) -> Peer {
        let peer = Peer {
            pipe: Arc::new(Mutex::new(Some(pipe))),
            closed: Arc::new(AtomicBool::new(false)),
        };
        let reader = peer.clone();
        thread::spawn(move || {
            loop {
                let arrived = {
                    let mut pipe = lock(&reader.pipe);
                    match pipe.as_mut() {
                        None => break,
                        Some(pipe) => match files_win::pipe_waiting_bytes(pipe) {
                            Ok(0) => Ok(None),
                            Ok(_) => read_frame(pipe).map(Some),
                            Err(e) => Err(e),
                        },
                    }
                };
                match arrived {
                    Ok(Some(message)) => on_message(&reader, message),
                    Ok(None) => thread::sleep(LOOK_EVERY),
                    Err(_) => break,
                }
            }
            reader.close();
            on_closed();
        });
        peer
    }

    /// Sends `message`; Err once either end has gone.
    pub fn send(&self, message: &Message) -> io::Result<()> {
        match lock(&self.pipe).as_mut() {
            Some(pipe) => write_frame(pipe, message),
            None => Err(io::ErrorKind::BrokenPipe.into()),
        }
    }

    /// Closes the pipe for every copy of this end; the other end hears it go.
    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        drop(lock(&self.pipe).take());
    }

    /// Whether the other end has gone.
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;
    use crate::frame::VERSION;

    fn message(kind: &str) -> Message {
        Message {
            v: VERSION,
            id: 1,
            kind: kind.to_owned(),
            body: serde_json::Value::Null,
        }
    }

    #[test]
    fn both_ends_write_whenever_they_like() {
        let name = format!(
            r"\\.\pipe\io.github.thejaydenproject.files.test-peer-{}",
            std::process::id()
        );
        let listener = files_win::pipe_server(&name).unwrap();
        let client = files_win::pipe_client(&name).unwrap();
        let server = listener.accept().unwrap();
        // The server answers each ping; the client hears everything.
        let answering = Peer::start(
            server,
            |peer, m| {
                if m.kind == "ping" {
                    peer.send(&message("pong")).unwrap();
                }
            },
            || {},
        );
        let (heard, hear) = mpsc::channel();
        let (gone, hear_gone) = mpsc::channel();
        let asking = Peer::start(
            client,
            move |_, m| heard.send(m.kind).unwrap(),
            move || gone.send(()).unwrap(),
        );
        // Both ends are reading all along; neither write waits on the other's read.
        answering.send(&message("tray.action")).unwrap();
        asking.send(&message("ping")).unwrap();
        let wait = Duration::from_secs(5);
        let mut got = vec![
            hear.recv_timeout(wait).unwrap(),
            hear.recv_timeout(wait).unwrap(),
        ];
        got.sort();
        assert_eq!(got, ["pong", "tray.action"]);
        answering.close();
        hear_gone
            .recv_timeout(wait)
            .expect("the client hears the server go");
        assert!(asking.is_closed());
        assert!(asking.send(&message("ping")).is_err());
    }
}
