//! The shell's COM objects want single-threaded apartments: a few threads that each live
//! in one, take jobs in turn, and handle their window messages between jobs.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

type Job = Box<dyn FnOnce() + Send>;

/// How long an idle thread waits for a job before it handles its messages again.
const PUMP_EVERY: Duration = Duration::from_millis(100);

/// Threads in COM single-threaded apartments; dropping the pool ends them.
pub struct StaPool {
    jobs: Sender<Job>,
}

impl StaPool {
    pub fn new(threads: usize) -> StaPool {
        let (tx, rx) = mpsc::channel::<Job>();
        let rx = Arc::new(Mutex::new(rx));
        for _ in 0..threads.max(1) {
            let rx = rx.clone();
            std::thread::Builder::new()
                .name("shell".into())
                .spawn(move || serve(&rx))
                .expect("Windows couldn't start a thread for icons");
        }
        StaPool { jobs: tx }
    }

    /// Runs `job` on one of the threads, without waiting for it.
    pub fn spawn(&self, job: impl FnOnce() + Send + 'static) {
        // Every thread holds the receiver until the pool is dropped, so this can't fail.
        let _ = self.jobs.send(Box::new(job));
    }

    /// Runs `f` on one of the threads and waits for its answer.
    ///
    /// # Panics
    /// When `f` panics.
    pub fn run<T: Send + 'static>(&self, f: impl FnOnce() -> T + Send + 'static) -> T {
        let (tx, rx) = mpsc::channel();
        self.spawn(move || {
            let _ = tx.send(f());
        });
        rx.recv().expect("a shell job panicked")
    }
}

fn serve(jobs: &Mutex<Receiver<Job>>) {
    let _com = files_win::ComApartment::enter();
    loop {
        files_win::pump_messages();
        let next = jobs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .recv_timeout(PUMP_EVERY);
        match next {
            // A job that panics loses its answer (`run` then panics), not the thread.
            Ok(job) => {
                let _ = catch_unwind(AssertUnwindSafe(job));
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_returns_what_the_job_returns() {
        let pool = StaPool::new(2);
        assert_eq!(pool.run(|| 6 * 7), 42);
        let other = pool.run(|| std::thread::current().name().map(str::to_owned));
        assert_eq!(other.as_deref(), Some("shell"));
    }

    #[test]
    fn spawn_runs_a_job_without_waiting() {
        let pool = StaPool::new(1);
        let (tx, rx) = std::sync::mpsc::channel();
        pool.spawn(move || tx.send("done").unwrap());
        assert_eq!(
            rx.recv_timeout(std::time::Duration::from_secs(2)),
            Ok("done")
        );
    }
}
