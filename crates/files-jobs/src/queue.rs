//! Which jobs wait, which run, and the hard disks the running ones hold (DESIGN D-33).

use std::any::Any;
use std::collections::{HashMap, HashSet, VecDeque};
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use files_core::{ErrorCode, IpcError};
use files_ipc::{AdminDone, AdminRequest};

use crate::{
    AnswerDto, DiskId, Elevator, JobId, JobProgress, JobState, JobSummary, JobWork, LISTED,
    Question,
};

/// Progress that only moves counts goes out at most this often; state changes go at once.
const PROGRESS_EVERY: Duration = Duration::from_millis(100);

type Sink = Arc<dyn Fn(JobProgress) + Send + Sync>;

/// Runs jobs one at a time per hard disk; jobs that touch only SSDs run side by side.
pub struct Queue {
    shared: Arc<Shared>,
}

struct Shared {
    is_hard_disk: Box<dyn Fn(&DiskId) -> bool + Send + Sync>,
    /// The elevated helper, once the app has one: Retry as admin and admin mode use it.
    elevator: Mutex<Option<Arc<dyn Elevator>>>,
    last_id: AtomicU64,
    board: Mutex<Board>,
}

/// The jobs that haven't ended, and the hard disks held by those running.
#[derive(Default)]
struct Board {
    /// Oldest first.
    waiting: VecDeque<Waiting>,
    orders: HashMap<JobId, Arc<Orders>>,
    busy: HashSet<DiskId>,
}

struct Waiting {
    id: JobId,
    work: Box<dyn JobWork>,
    sink: Sink,
    hard_disks: Vec<DiskId>,
    orders: Arc<Orders>,
}

/// What the queue's callers ask of one job.
#[derive(Default)]
struct Orders {
    now: Mutex<Order>,
    changed: Condvar,
}

#[derive(Default)]
struct Order {
    paused: bool,
    cancelled: bool,
    asking: bool,
    /// The seq of the progress that carried the open question: an answer must name it.
    asking_seq: u64,
    answer: Option<AnswerDto>,
}

impl Queue {
    /// `seek_penalty` says whether a disk is a hard disk; it is asked when a job is queued.
    pub fn new(seek_penalty: impl Fn(&DiskId) -> bool + Send + Sync + 'static) -> Queue {
        Queue {
            shared: Arc::new(Shared {
                is_hard_disk: Box::new(seek_penalty),
                elevator: Mutex::new(None),
                last_id: AtomicU64::new(0),
                board: Mutex::new(Board::default()),
            }),
        }
    }

    /// The elevated helper jobs started from now on use.
    pub fn set_elevator(&self, elevator: Arc<dyn Elevator>) {
        *lock(&self.shared.elevator) = Some(elevator);
    }

    /// Queues `work`. It starts once no running job holds a hard disk it needs; every
    /// change reaches `sink`, starting with `Starting`.
    pub fn start(&self, work: Box<dyn JobWork>, sink: Sink) -> JobId {
        let id = JobId(self.shared.last_id.fetch_add(1, Ordering::Relaxed) + 1);
        let hard_disks = work
            .disks()
            .into_iter()
            .filter(|d| (self.shared.is_hard_disk)(d))
            .collect();
        sink(JobProgress::new(id, 1, JobState::Starting));
        let orders = Arc::new(Orders::default());
        {
            let mut board = lock(&self.shared.board);
            board.orders.insert(id, Arc::clone(&orders));
            board.waiting.push_back(Waiting {
                id,
                work,
                sink,
                hard_disks,
                orders,
            });
        }
        Shared::start_ready(&self.shared);
        id
    }

    /// Answers the job's open question, the one its progress `seq` carried; ignored when
    /// it has none, or when the answer was meant for an earlier question (a held key, a
    /// double click), so no question is answered unseen.
    pub fn answer(&self, job: JobId, seq: u64, answer: AnswerDto) {
        self.order(job, |o| {
            if o.asking && o.asking_seq == seq {
                o.answer = Some(answer);
            }
        });
    }

    /// The job stops at its next checkpoint until resumed.
    pub fn pause(&self, job: JobId) {
        self.order(job, |o| o.paused = true);
    }

    pub fn resume(&self, job: JobId) {
        self.order(job, |o| o.paused = false);
    }

    /// Ends the job: at once while it waits to start, otherwise at its next checkpoint or
    /// question.
    pub fn cancel(&self, job: JobId) {
        let waiting = {
            let mut board = lock(&self.shared.board);
            match board.waiting.iter().position(|w| w.id == job) {
                Some(at) => {
                    board.orders.remove(&job);
                    board.waiting.remove(at)
                }
                None => None,
            }
        };
        match waiting {
            Some(w) => (w.sink)(JobProgress::new(job, 2, JobState::Cancelled)),
            None => self.order(job, |o| o.cancelled = true),
        }
    }

    fn order(&self, job: JobId, change: impl FnOnce(&mut Order)) {
        let orders = lock(&self.shared.board).orders.get(&job).cloned();
        if let Some(orders) = orders {
            change(&mut lock(&orders.now));
            orders.changed.notify_all();
        }
    }
}

impl Shared {
    /// Starts every waiting job whose hard disks are all free, oldest first.
    // SIMPLIFICATION: a job whose disks are free starts before an older one waiting for a
    // busy disk, so a job needing two hard disks can be overtaken again and again by a
    // steady stream of jobs on one of them. Upgrade path: reserve the oldest job's disks.
    fn start_ready(shared: &Arc<Shared>) {
        let ready = {
            let mut guard = lock(&shared.board);
            let board = &mut *guard;
            let mut ready = Vec::new();
            let mut at = 0;
            while at < board.waiting.len() {
                if board.waiting[at]
                    .hard_disks
                    .iter()
                    .all(|d| !board.busy.contains(d))
                {
                    let job = board.waiting.remove(at).expect("`at` is in range");
                    board.busy.extend(job.hard_disks.iter().cloned());
                    ready.push(job);
                } else {
                    at += 1;
                }
            }
            ready
        };
        for job in ready {
            Self::launch(Arc::clone(shared), job);
        }
    }

    fn launch(shared: Arc<Shared>, job: Waiting) {
        let Waiting {
            id,
            mut work,
            sink,
            hard_disks,
            orders,
        } = job;
        let elevator = lock(&shared.elevator).clone();
        let release = Release {
            shared,
            id,
            hard_disks,
        };
        let failed_sink = Arc::clone(&sink);
        let spawned = thread::Builder::new()
            .name(format!("files-job-{}", id.0))
            .spawn(move || {
                // Dropped last, even if a panic gets past catch_unwind.
                let _release = release;
                let mut ctx = JobCtx::new(id, orders, sink, elevator);
                ctx.set_state(JobState::Running);
                let outcome = panic::catch_unwind(AssertUnwindSafe(|| work.run(&mut ctx)));
                ctx.finish(outcome);
            });
        // The closure, and the Release in it, was dropped with the error, freeing the disks.
        if let Err(e) = spawned {
            let error = IpcError::new(ErrorCode::Internal, "The job couldn't start.")
                .with_detail(e.to_string());
            failed_sink(JobProgress {
                error: Some(error),
                ..JobProgress::new(id, 2, JobState::Failed)
            });
        }
    }
}

/// Frees a job's hard disks when it ends, then starts what can go.
struct Release {
    shared: Arc<Shared>,
    id: JobId,
    hard_disks: Vec<DiskId>,
}

impl Drop for Release {
    fn drop(&mut self) {
        {
            let mut board = lock(&self.shared.board);
            for disk in &self.hard_disks {
                board.busy.remove(disk);
            }
            board.orders.remove(&self.id);
        }
        Shared::start_ready(&self.shared);
    }
}

/// A running job's link to the queue: progress goes out; pause, cancel and answers come in.
pub struct JobCtx {
    orders: Arc<Orders>,
    sink: Sink,
    now: JobProgress,
    last_sent: Option<Instant>,
    elevator: Option<Arc<dyn Elevator>>,
}

impl JobCtx {
    fn new(
        id: JobId,
        orders: Arc<Orders>,
        sink: Sink,
        elevator: Option<Arc<dyn Elevator>>,
    ) -> Self {
        // `Starting` went out as the first progress when the job was queued.
        Self {
            orders,
            sink,
            now: JobProgress::new(id, 1, JobState::Starting),
            last_sent: None,
            elevator,
        }
    }

    pub fn id(&self) -> JobId {
        self.now.job
    }

    /// The job's items by name, for its card: the first `LISTED` of `total`.
    pub(crate) fn list(&mut self, names: impl IntoIterator<Item = String>, total: usize) {
        self.now.listed = names.into_iter().take(LISTED).collect();
        self.now.listed_more = total.saturating_sub(self.now.listed.len()) as u64;
        self.send();
    }

    /// The bytes still to go, by the job's count.
    pub(crate) fn bytes_left(&self) -> u64 {
        self.now.bytes_total.saturating_sub(self.now.bytes_done)
    }

    /// Pauses the job itself, saying why (a full disk), until it is resumed (Go on) or
    /// cancelled; `Err` with code `Cancelled` in the second case.
    pub(crate) fn pause_for(&mut self, why: IpcError) -> Result<(), IpcError> {
        lock(&self.orders.now).paused = true;
        let was = self.now.state;
        self.now.error = Some(why);
        self.set_state(JobState::Paused);
        let cancelled = {
            let order = lock(&self.orders.now);
            let order = self
                .orders
                .changed
                .wait_while(order, |o| o.paused && !o.cancelled)
                .unwrap_or_else(PoisonError::into_inner);
            order.cancelled
        };
        self.now.error = None;
        if cancelled {
            return Err(cancelled_error());
        }
        self.set_state(was);
        Ok(())
    }

    /// Admin mode is on: a failure admin rights would fix goes to the helper at once.
    pub(crate) fn admin_is_on(&self) -> bool {
        self.elevator.as_ref().is_some_and(|e| e.is_on())
    }

    /// Runs `request` through the elevated helper.
    pub(crate) fn run_as_admin(&mut self, request: AdminRequest) -> Result<AdminDone, IpcError> {
        match &self.elevator {
            Some(elevator) => elevator.run(request),
            None => Err(IpcError::new(
                ErrorCode::Unsupported,
                "Files can't act as administrator here.",
            )),
        }
    }

    /// Moves to `Counting` or `Running`.
    pub fn set_state(&mut self, state: JobState) {
        if self.now.state != state {
            self.now.state = state;
            self.send();
        }
    }

    pub fn set_totals(&mut self, items: u64, bytes: u64) {
        self.now.items_total = items;
        self.now.bytes_total = bytes;
        self.send();
    }

    /// Counts the work done so far.
    pub fn progress(&mut self, items_done: u64, bytes_done: u64, current: Option<&str>) {
        self.now.items_done = items_done;
        self.now.bytes_done = bytes_done;
        self.now.current = current.map(str::to_owned);
        if self
            .last_sent
            .is_none_or(|at| at.elapsed() >= PROGRESS_EVERY)
        {
            self.send();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        lock(&self.orders.now).cancelled
    }

    /// Whether Pause was pressed: a transfer stops where it is, and `checkpoint` waits.
    pub fn is_paused(&self) -> bool {
        lock(&self.orders.now).paused
    }

    /// What to tell beside the counts once the job ends well (items it passed over, and
    /// why): its last progress carries it as `error`.
    pub fn note(&mut self, problem: IpcError) {
        self.now.error = Some(problem);
    }

    /// Waits here while the job is paused; `Err` with code `Cancelled` once it is cancelled.
    pub fn checkpoint(&mut self) -> Result<(), IpcError> {
        let (paused, cancelled) = {
            let order = lock(&self.orders.now);
            (order.paused, order.cancelled)
        };
        if cancelled {
            return Err(cancelled_error());
        }
        if !paused {
            return Ok(());
        }
        let was = self.now.state;
        self.set_state(JobState::Paused);
        let cancelled = {
            let order = lock(&self.orders.now);
            let order = self
                .orders
                .changed
                .wait_while(order, |o| o.paused && !o.cancelled)
                .unwrap_or_else(PoisonError::into_inner);
            order.cancelled
        };
        if cancelled {
            return Err(cancelled_error());
        }
        self.set_state(was);
        Ok(())
    }

    /// Asks the UI and waits for the answer; `Err` with code `Cancelled` if the job is
    /// cancelled first.
    pub fn ask(&mut self, question: Question) -> Result<AnswerDto, IpcError> {
        {
            let mut order = lock(&self.orders.now);
            if order.cancelled {
                return Err(cancelled_error());
            }
            order.asking = true;
            // The question goes out on the next progress, which takes the next seq.
            order.asking_seq = self.now.seq + 1;
            order.answer = None;
        }
        let was = self.now.state;
        self.now.question = Some(question);
        self.set_state(JobState::WaitingForAnswer);
        let answer = {
            let order = lock(&self.orders.now);
            let mut order = self
                .orders
                .changed
                .wait_while(order, |o| o.answer.is_none() && !o.cancelled)
                .unwrap_or_else(PoisonError::into_inner);
            order.asking = false;
            if order.cancelled {
                None
            } else {
                order.answer.take()
            }
        };
        self.now.question = None;
        let Some(answer) = answer else {
            return Err(cancelled_error());
        };
        self.set_state(was);
        Ok(answer)
    }

    /// Sends the job's last progress: `Done`, `Failed` or `Cancelled`.
    fn finish(mut self, outcome: thread::Result<Result<JobSummary, IpcError>>) {
        let cancelled = self.is_cancelled();
        self.now.question = None;
        self.now.current = None;
        match outcome {
            Ok(Ok(summary)) => {
                self.now.state = JobState::Done;
                self.now.summary = Some(summary);
            }
            Ok(Err(e)) if cancelled || e.code == ErrorCode::Cancelled => {
                self.now.state = JobState::Cancelled;
            }
            Ok(Err(e)) => {
                self.now.state = JobState::Failed;
                self.now.error = Some(e);
            }
            Err(panic) => {
                self.now.state = JobState::Failed;
                self.now.error = Some(
                    IpcError::new(ErrorCode::Internal, "Something unexpected went wrong.")
                        .with_detail(panic_text(panic.as_ref())),
                );
            }
        }
        self.send();
    }

    fn send(&mut self) {
        self.now.seq += 1;
        (self.sink)(self.now.clone());
        self.last_sent = Some(Instant::now());
    }
}

pub(crate) fn cancelled_error() -> IpcError {
    IpcError::new(ErrorCode::Cancelled, "Cancelled.")
}

fn panic_text(panic: &(dyn Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a job panicked".to_owned())
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
