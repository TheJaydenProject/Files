//! Copies one file as Files does, for the fault tests to kill mid-copy:
//! `copier <source> <target folder>`; exits 0 once the copy is done.

#![forbid(unsafe_code)]

use std::sync::{Arc, Mutex, mpsc};

use files_jobs::{CopyJob, CopyMode, JobProgress, JobState, Queue};

fn main() {
    let mut args = std::env::args_os().skip(1);
    let (Some(source), Some(target)) = (args.next(), args.next()) else {
        eprintln!("usage: copier <source> <target folder>");
        std::process::exit(2);
    };
    let (send, states) = mpsc::channel();
    let send = Mutex::new(send);
    let queue = Queue::new(|_| false);
    queue.start(
        Box::new(CopyJob::new(
            vec![source.into()],
            target.into(),
            CopyMode::Copy,
        )),
        Arc::new(move |progress: JobProgress| {
            if let Ok(send) = send.lock() {
                let _ = send.send(progress.state);
            }
        }),
    );
    for state in states {
        match state {
            JobState::Done => std::process::exit(0),
            JobState::Failed | JobState::Cancelled => std::process::exit(1),
            _ => {}
        }
    }
}
