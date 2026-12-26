//! The job queue (Task 3.1, DESIGN D-33): one job at a time per hard disk, side by side on
//! SSDs, and pause, resume, cancel and questions reaching a running job.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use files_core::{ErrorCode, IpcError};
use files_jobs::{
    Answer, AnswerDto, DiskId, ItemInfo, JobCtx, JobId, JobProgress, JobState, JobSummary, JobWork,
    Question, Queue,
};

/// Long enough for any step on a busy machine; a test that waits this long has failed.
const WAIT: Duration = Duration::from_secs(10);
/// How long "this does not happen" is watched for.
const QUIET: Duration = Duration::from_millis(200);

/// Every progress the queue sent, in order.
#[derive(Default)]
struct Recorder {
    events: Mutex<Vec<JobProgress>>,
    changed: Condvar,
}

impl Recorder {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn sink(self: &Arc<Self>) -> Arc<dyn Fn(JobProgress) + Send + Sync> {
        let me = Arc::clone(self);
        Arc::new(move |p| {
            me.events.lock().unwrap().push(p);
            me.changed.notify_all();
        })
    }

    /// The job's first progress in `state`, waiting for it; fails the test after WAIT.
    fn wait_state(&self, job: JobId, state: JobState) -> JobProgress {
        let events = self.events.lock().unwrap();
        let (events, waited) = self
            .changed
            .wait_timeout_while(events, WAIT, |e| {
                !e.iter().any(|p| p.job == job && p.state == state)
            })
            .unwrap();
        assert!(
            !waited.timed_out(),
            "job {job:?} never reached {state:?}; it went {:?}",
            states(&events, job)
        );
        events
            .iter()
            .find(|p| p.job == job && p.state == state)
            .cloned()
            .unwrap()
    }

    fn last_state(&self, job: JobId) -> Option<JobState> {
        let events = self.events.lock().unwrap();
        events.iter().rev().find(|p| p.job == job).map(|p| p.state)
    }

    /// Where the job's first progress in `state` sits among everything sent.
    fn position(&self, job: JobId, state: JobState) -> usize {
        let events = self.events.lock().unwrap();
        events
            .iter()
            .position(|p| p.job == job && p.state == state)
            .unwrap()
    }

    fn states(&self, job: JobId) -> Vec<JobState> {
        states(&self.events.lock().unwrap(), job)
    }

    fn seqs(&self, job: JobId) -> Vec<u64> {
        let events = self.events.lock().unwrap();
        events
            .iter()
            .filter(|p| p.job == job)
            .map(|p| p.seq)
            .collect()
    }
}

fn states(events: &[JobProgress], job: JobId) -> Vec<JobState> {
    events
        .iter()
        .filter(|p| p.job == job)
        .map(|p| p.state)
        .collect()
}

/// Waits until `f` holds; fails the test after WAIT.
fn eventually(what: &str, f: impl Fn() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(start.elapsed() < WAIT, "this never happened: {what}");
        thread::sleep(Duration::from_millis(1));
    }
}

/// Holds its disk until the test lets it go.
struct Gated {
    disk: DiskId,
    started: mpsc::Sender<()>,
    go: mpsc::Receiver<()>,
}

/// A gated job on `disk`, the receiver that hears it start and the sender that lets it go.
fn gated(disk: &str) -> (Box<Gated>, mpsc::Receiver<()>, mpsc::Sender<()>) {
    let (started, hear_start) = mpsc::channel();
    let (let_go, go) = mpsc::channel();
    let job = Gated {
        disk: DiskId(disk.to_owned()),
        started,
        go,
    };
    (Box::new(job), hear_start, let_go)
}

impl JobWork for Gated {
    fn run(&mut self, _ctx: &mut JobCtx) -> Result<JobSummary, IpcError> {
        self.started.send(()).unwrap();
        self.go
            .recv_timeout(WAIT)
            .expect("the test never let the job go");
        Ok(JobSummary::default())
    }

    fn disks(&self) -> Vec<DiskId> {
        vec![self.disk.clone()]
    }
}

/// Steps until told to stop, passing a checkpoint each step.
struct Looper {
    steps: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
}

fn looper() -> (Box<Looper>, Arc<AtomicU64>, Arc<AtomicBool>) {
    let steps = Arc::new(AtomicU64::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let job = Looper {
        steps: Arc::clone(&steps),
        stop: Arc::clone(&stop),
    };
    (Box::new(job), steps, stop)
}

impl JobWork for Looper {
    fn run(&mut self, ctx: &mut JobCtx) -> Result<JobSummary, IpcError> {
        while !self.stop.load(Ordering::SeqCst) {
            ctx.checkpoint()?;
            self.steps.fetch_add(1, Ordering::SeqCst);
            thread::sleep(Duration::from_millis(1));
        }
        Ok(JobSummary::default())
    }

    fn disks(&self) -> Vec<DiskId> {
        Vec::new()
    }
}

fn clash() -> Question {
    let side = |size| ItemInfo {
        name: "a.txt".to_owned(),
        is_dir: false,
        size: Some(size),
        modified_ms: 1_765_704_660_000,
    };
    Question::Clash {
        source: side(10),
        target: side(20),
    }
}

/// Asks one clash question and keeps the answer it got.
struct Asker {
    got: Arc<Mutex<Option<AnswerDto>>>,
}

impl JobWork for Asker {
    fn run(&mut self, ctx: &mut JobCtx) -> Result<JobSummary, IpcError> {
        let answer = ctx.ask(clash())?;
        *self.got.lock().unwrap() = Some(answer);
        Ok(JobSummary::default())
    }

    fn disks(&self) -> Vec<DiskId> {
        Vec::new()
    }
}

/// Fails at once on a hard disk.
struct Failing;

impl JobWork for Failing {
    fn run(&mut self, _ctx: &mut JobCtx) -> Result<JobSummary, IpcError> {
        Err(IpcError::new(ErrorCode::NotFound, "It's gone."))
    }

    fn disks(&self) -> Vec<DiskId> {
        vec![DiskId("hdd".to_owned())]
    }
}

/// Panics at once on a hard disk.
struct Panicking;

impl JobWork for Panicking {
    fn run(&mut self, _ctx: &mut JobCtx) -> Result<JobSummary, IpcError> {
        panic!("a bug in a job");
    }

    fn disks(&self) -> Vec<DiskId> {
        vec![DiskId("hdd".to_owned())]
    }
}

/// Runs a gated job on `disk` to the end, proving the disk is free.
fn assert_disk_free(queue: &Queue, rec: &Arc<Recorder>, disk: &str) {
    let (job, started, go) = gated(disk);
    let id = queue.start(job, rec.sink());
    started
        .recv_timeout(WAIT)
        .expect("a job on a free disk didn't start");
    go.send(()).unwrap();
    rec.wait_state(id, JobState::Done);
}

#[test]
fn two_jobs_on_one_hard_disk_run_one_after_another() {
    let queue = Queue::new(|_| true);
    let rec = Recorder::new();
    let (a, a_started, a_go) = gated("hdd");
    let (b, b_started, b_go) = gated("hdd");
    let ja = queue.start(a, rec.sink());
    let jb = queue.start(b, rec.sink());

    a_started.recv_timeout(WAIT).unwrap();
    assert!(
        b_started.recv_timeout(QUIET).is_err(),
        "the second job started while the first held the disk"
    );
    assert_eq!(rec.last_state(jb), Some(JobState::Starting));

    a_go.send(()).unwrap();
    rec.wait_state(ja, JobState::Done);
    b_started.recv_timeout(WAIT).unwrap();
    b_go.send(()).unwrap();
    rec.wait_state(jb, JobState::Done);
    assert!(rec.position(ja, JobState::Done) < rec.position(jb, JobState::Running));
}

#[test]
fn jobs_on_ssd_run_side_by_side() {
    let queue = Queue::new(|_| false);
    let rec = Recorder::new();
    let (a, a_started, a_go) = gated("ssd");
    let (b, b_started, b_go) = gated("ssd");
    let ja = queue.start(a, rec.sink());
    let jb = queue.start(b, rec.sink());

    // Both are running before either is let go.
    a_started.recv_timeout(WAIT).unwrap();
    b_started.recv_timeout(WAIT).unwrap();
    a_go.send(()).unwrap();
    b_go.send(()).unwrap();
    rec.wait_state(ja, JobState::Done);
    rec.wait_state(jb, JobState::Done);
}

#[test]
fn jobs_on_two_hard_disks_run_side_by_side() {
    let queue = Queue::new(|_| true);
    let rec = Recorder::new();
    let (a, a_started, a_go) = gated("hdd-1");
    let (b, b_started, b_go) = gated("hdd-2");
    let ja = queue.start(a, rec.sink());
    let jb = queue.start(b, rec.sink());

    a_started.recv_timeout(WAIT).unwrap();
    b_started.recv_timeout(WAIT).unwrap();
    a_go.send(()).unwrap();
    b_go.send(()).unwrap();
    rec.wait_state(ja, JobState::Done);
    rec.wait_state(jb, JobState::Done);
}

#[test]
fn pause_and_resume() {
    let queue = Queue::new(|_| false);
    let rec = Recorder::new();
    let (job, steps, stop) = looper();
    let id = queue.start(job, rec.sink());
    eventually("the job steps", || steps.load(Ordering::SeqCst) > 0);

    queue.pause(id);
    rec.wait_state(id, JobState::Paused);
    let paused_at = steps.load(Ordering::SeqCst);
    thread::sleep(QUIET);
    assert_eq!(
        steps.load(Ordering::SeqCst),
        paused_at,
        "a paused job kept working"
    );

    queue.resume(id);
    eventually("the job steps again", || {
        steps.load(Ordering::SeqCst) > paused_at
    });
    stop.store(true, Ordering::SeqCst);
    rec.wait_state(id, JobState::Done);
    assert_eq!(
        rec.states(id),
        [
            JobState::Starting,
            JobState::Running,
            JobState::Paused,
            JobState::Running,
            JobState::Done
        ]
    );
    let seqs = rec.seqs(id);
    assert!(
        seqs.windows(2).all(|w| w[0] < w[1]),
        "sequence numbers must rise: {seqs:?}"
    );
}

#[test]
fn cancel_reaches_cancelled() {
    let queue = Queue::new(|_| false);
    let rec = Recorder::new();
    let (job, steps, _stop) = looper();
    let id = queue.start(job, rec.sink());
    eventually("the job steps", || steps.load(Ordering::SeqCst) > 0);

    queue.cancel(id);
    let last = rec.wait_state(id, JobState::Cancelled);
    assert_eq!(last.error, None);
}

#[test]
fn cancelling_a_paused_job_ends_it() {
    let queue = Queue::new(|_| false);
    let rec = Recorder::new();
    let (job, steps, _stop) = looper();
    let id = queue.start(job, rec.sink());
    eventually("the job steps", || steps.load(Ordering::SeqCst) > 0);

    queue.pause(id);
    rec.wait_state(id, JobState::Paused);
    queue.cancel(id);
    rec.wait_state(id, JobState::Cancelled);
}

#[test]
fn a_job_cancelled_while_waiting_for_its_disk_never_runs() {
    let queue = Queue::new(|_| true);
    let rec = Recorder::new();
    let (a, a_started, a_go) = gated("hdd");
    let (b, b_started, _b_go) = gated("hdd");
    let ja = queue.start(a, rec.sink());
    let jb = queue.start(b, rec.sink());
    a_started.recv_timeout(WAIT).unwrap();

    queue.cancel(jb);
    rec.wait_state(jb, JobState::Cancelled);
    a_go.send(()).unwrap();
    rec.wait_state(ja, JobState::Done);
    assert!(
        b_started.recv_timeout(QUIET).is_err(),
        "a cancelled job ran"
    );
    assert_eq!(rec.states(jb), [JobState::Starting, JobState::Cancelled]);
}

#[test]
fn a_question_waits_for_an_answer() {
    let queue = Queue::new(|_| false);
    let rec = Recorder::new();
    let got = Arc::new(Mutex::new(None));
    let id = queue.start(
        Box::new(Asker {
            got: Arc::clone(&got),
        }),
        rec.sink(),
    );

    let asked = rec.wait_state(id, JobState::WaitingForAnswer);
    assert_eq!(asked.question, Some(clash()));
    thread::sleep(QUIET);
    assert_eq!(
        *got.lock().unwrap(),
        None,
        "the job went on without an answer"
    );

    let answer = AnswerDto {
        answer: Answer::KeepBoth,
        for_all: false,
    };
    queue.answer(id, answer);
    let done = rec.wait_state(id, JobState::Done);
    assert_eq!(*got.lock().unwrap(), Some(answer));
    assert_eq!(done.question, None);
}

#[test]
fn cancelling_a_question_cancels_the_job() {
    let queue = Queue::new(|_| false);
    let rec = Recorder::new();
    let got = Arc::new(Mutex::new(None));
    let id = queue.start(
        Box::new(Asker {
            got: Arc::clone(&got),
        }),
        rec.sink(),
    );
    rec.wait_state(id, JobState::WaitingForAnswer);

    queue.cancel(id);
    rec.wait_state(id, JobState::Cancelled);
    assert_eq!(*got.lock().unwrap(), None);
}

#[test]
fn a_failing_job_reports_why_and_frees_its_disk() {
    let queue = Queue::new(|_| true);
    let rec = Recorder::new();
    let id = queue.start(Box::new(Failing), rec.sink());

    let failed = rec.wait_state(id, JobState::Failed);
    assert_eq!(failed.error.map(|e| e.code), Some(ErrorCode::NotFound));
    assert_disk_free(&queue, &rec, "hdd");
}

#[test]
fn a_job_that_panics_fails_and_frees_its_disk() {
    let queue = Queue::new(|_| true);
    let rec = Recorder::new();
    let id = queue.start(Box::new(Panicking), rec.sink());

    let failed = rec.wait_state(id, JobState::Failed);
    assert_eq!(failed.error.map(|e| e.code), Some(ErrorCode::Internal));
    assert_disk_free(&queue, &rec, "hdd");
}
