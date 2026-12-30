//! What the job tests share: a recorder of every progress and ways to wait on it.
#![allow(dead_code)] // each test file uses its own part

use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use files_jobs::{JobId, JobProgress, JobState};

pub mod fake_server;

/// Long enough for any step on a busy machine; a test that waits this long has failed.
pub const WAIT: Duration = Duration::from_secs(10);
/// How long "this does not happen" is watched for.
pub const QUIET: Duration = Duration::from_millis(200);

pub type Sink = Arc<dyn Fn(JobProgress) + Send + Sync>;

/// Every progress the queue sent, in order.
#[derive(Default)]
pub struct Recorder {
    events: Mutex<Vec<JobProgress>>,
    changed: Condvar,
}

impl Recorder {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn sink(self: &Arc<Self>) -> Sink {
        self.sink_with(|_| {})
    }

    /// A sink that first runs `also` on the job's own thread, so a test can act at an
    /// exact point in a job.
    pub fn sink_with(
        self: &Arc<Self>,
        also: impl Fn(&JobProgress) + Send + Sync + 'static,
    ) -> Sink {
        let me = Arc::clone(self);
        Arc::new(move |p| {
            also(&p);
            me.events.lock().unwrap().push(p);
            me.changed.notify_all();
        })
    }

    /// The job's first progress after `seq` that matches, waiting for it; fails the test
    /// after WAIT.
    pub fn wait_after(
        &self,
        job: JobId,
        seq: u64,
        what: impl Fn(&JobProgress) -> bool,
    ) -> JobProgress {
        let found = |e: &[JobProgress]| {
            e.iter()
                .find(|p| p.job == job && p.seq > seq && what(p))
                .cloned()
        };
        let events = self.events.lock().unwrap();
        let (events, waited) = self
            .changed
            .wait_timeout_while(events, WAIT, |e| found(e).is_none())
            .unwrap();
        assert!(
            !waited.timed_out(),
            "job {job:?} never got there; it went {:?}",
            states(&events, job)
        );
        found(&events).unwrap()
    }

    /// The job's first progress in `state`, waiting for it.
    pub fn wait_state(&self, job: JobId, state: JobState) -> JobProgress {
        self.wait_after(job, 0, |p| p.state == state)
    }

    /// The job's last progress, waiting for it to end.
    pub fn wait_end(&self, job: JobId) -> JobProgress {
        self.wait_after(job, 0, |p| ended(p.state))
    }

    pub fn last_state(&self, job: JobId) -> Option<JobState> {
        let events = self.events.lock().unwrap();
        events.iter().rev().find(|p| p.job == job).map(|p| p.state)
    }

    /// Where the job's first progress in `state` sits among everything sent.
    pub fn position(&self, job: JobId, state: JobState) -> usize {
        let events = self.events.lock().unwrap();
        events
            .iter()
            .position(|p| p.job == job && p.state == state)
            .unwrap()
    }

    pub fn states(&self, job: JobId) -> Vec<JobState> {
        states(&self.events.lock().unwrap(), job)
    }

    pub fn seqs(&self, job: JobId) -> Vec<u64> {
        let events = self.events.lock().unwrap();
        events
            .iter()
            .filter(|p| p.job == job)
            .map(|p| p.seq)
            .collect()
    }
}

pub fn ended(state: JobState) -> bool {
    matches!(
        state,
        JobState::Done | JobState::Failed | JobState::Cancelled
    )
}

pub fn states(events: &[JobProgress], job: JobId) -> Vec<JobState> {
    events
        .iter()
        .filter(|p| p.job == job)
        .map(|p| p.state)
        .collect()
}

/// Waits until `f` holds; fails the test after WAIT.
pub fn eventually(what: &str, f: impl Fn() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(start.elapsed() < WAIT, "this never happened: {what}");
        thread::sleep(Duration::from_millis(1));
    }
}
