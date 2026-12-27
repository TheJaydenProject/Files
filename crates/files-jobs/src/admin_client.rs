//! Files' side of the elevated helper (DESIGN §7.4, D-17): started through UAC when a job
//! is told "Retry as admin" or admin mode is turned on, checked before it is trusted, and
//! stopped when admin mode ends; closing the pipe ends the helper.

use std::fs::File;
use std::hash::{BuildHasher, RandomState};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant};

use files_core::{ErrorCode, IpcError};
use files_ipc::{
    AdminDone, AdminRequest, pipe_name, read_frame, read_reply, request_message, sid_hash,
    verify_client, write_frame,
};
use files_win::{Elevated, PipeListener, StartWindow};

use crate::journal::now_ms;

/// What a job asks of the elevated helper.
pub trait Elevator: Send + Sync {
    /// Admin mode is on: the helper runs, and a failure it can fix goes to it at once.
    fn is_on(&self) -> bool;
    /// Runs `request` as administrator, starting the helper (one UAC prompt) first when
    /// admin mode is off.
    fn run(&self, request: AdminRequest) -> Result<AdminDone, IpcError>;
}

/// ERROR_CANCELLED: the UAC prompt was answered No.
const ERROR_CANCELLED: i32 = 1223;
/// How long a started helper has to connect and be checked.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

fn refused() -> IpcError {
    IpcError::new(
        ErrorCode::AccessDenied,
        "Not done: administrator rights were refused.",
    )
    .admin_would_help()
}

fn unverified() -> IpcError {
    IpcError::new(
        ErrorCode::Internal,
        "The administrator helper couldn't be checked, so Files didn't use it.",
    )
}

fn stopped() -> IpcError {
    IpcError::new(ErrorCode::Internal, "The administrator helper stopped.").admin_would_help()
}

fn failed(e: std::io::Error) -> IpcError {
    IpcError::new(
        ErrorCode::Internal,
        "The administrator helper couldn't be started.",
    )
    .with_detail(e.to_string())
}

/// Waits for the helper started as `child` to connect to `listener` (named `name`) and
/// checks it: the same process, running this program, elevated when `require_elevated`.
/// A helper that quits first, or takes too long, is given up on.
pub fn accept_helper(
    listener: PipeListener,
    name: &str,
    child: u32,
    has_quit: impl Fn() -> bool,
    require_elevated: bool,
) -> Result<File, IpcError> {
    let (send, connected) = mpsc::channel();
    thread::spawn(move || {
        let _ = send.send(listener.accept());
    });
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    let pipe = loop {
        match connected.recv_timeout(Duration::from_millis(100)) {
            Ok(Ok(pipe)) => break pipe,
            Ok(Err(e)) => return Err(failed(e)),
            Err(RecvTimeoutError::Timeout) if !has_quit() && Instant::now() < deadline => {}
            Err(_) => {
                // Ends the listener's wait, so its thread goes too.
                files_win::pipe_wake(name);
                return Err(unverified());
            }
        }
    };
    verify_client(&pipe, child, require_elevated).map_err(|e| {
        tracing::warn!(error = %e, "the elevated helper failed its check");
        unverified()
    })?;
    Ok(pipe)
}

/// Starts the helper through UAC and connects to it, checked.
fn launch(exe: &Path) -> Result<(File, Elevated), IpcError> {
    let sid = files_win::user_sid().map_err(failed)?;
    let nonce = RandomState::new().hash_one((std::process::id(), now_ms()));
    let name = pipe_name(&format!("admin-{nonce:016x}"), &sid_hash(&sid));
    // Made before the helper starts, with the first-instance flag: a program squatting on
    // the name makes this fail instead of the helper talking to it.
    let listener = files_win::pipe_server(&name).map_err(failed)?;
    let parameters = format!(
        "--files-admin --pipe {name} --parent {}",
        std::process::id()
    );
    let child = files_win::run_elevated(exe, &parameters, StartWindow::Hidden).map_err(|e| {
        if e.raw_os_error() == Some(ERROR_CANCELLED) {
            refused()
        } else {
            failed(e)
        }
    })?;
    let pipe = accept_helper(
        listener,
        &name,
        child.pid(),
        || child.exit_code().is_some(),
        true,
    )?;
    Ok((pipe, child))
}

/// A running helper.
struct Live {
    pipe: File,
    /// Kept so the process handle stays open while the helper runs.
    _child: Elevated,
    until_ms: i64,
    next_id: u64,
}

/// The elevated helper as the app runs it: admin mode on for `admin.minutes` at a time.
pub struct AdminHelper {
    exe: PathBuf,
    minutes: AtomicU32,
    live: Mutex<Option<Live>>,
    /// Rises each time admin mode turns on, so an old timer leaves a new session alone.
    session: AtomicU64,
    /// Told when admin mode ends: Some(end, ms since the epoch) on, None off.
    changed: Box<dyn Fn(Option<i64>) + Send + Sync>,
    me: Weak<AdminHelper>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl AdminHelper {
    /// The helper `exe --files-admin` (this program), on for `minutes` at a time.
    pub fn new(
        exe: PathBuf,
        minutes: u32,
        changed: impl Fn(Option<i64>) + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            exe,
            minutes: AtomicU32::new(minutes),
            live: Mutex::new(None),
            session: AtomicU64::new(0),
            changed: Box::new(changed),
            me: me.clone(),
        })
    }

    /// `[admin] minutes`, for the next time admin mode turns on.
    pub fn set_minutes(&self, minutes: u32) {
        self.minutes.store(minutes, Ordering::Relaxed);
    }

    /// When admin mode ends (ms since the epoch), or None when it's off.
    pub fn until_ms(&self) -> Option<i64> {
        lock(&self.live).as_ref().map(|live| live.until_ms)
    }

    /// Turns admin mode on, if it isn't: one UAC prompt, then the helper runs for
    /// `admin.minutes`. When it ends.
    pub fn turn_on(&self) -> Result<i64, IpcError> {
        let mut live = lock(&self.live);
        if let Some(on) = live.as_ref() {
            return Ok(on.until_ms);
        }
        let (pipe, child) = launch(&self.exe)?;
        let minutes = self.minutes.load(Ordering::Relaxed).max(1);
        let until_ms = now_ms() + i64::from(minutes) * 60_000;
        *live = Some(Live {
            pipe,
            _child: child,
            until_ms,
            next_id: 1,
        });
        drop(live);
        let session = self.session.fetch_add(1, Ordering::SeqCst) + 1;
        let me = self.me.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(u64::from(minutes) * 60));
            if let Some(helper) = me.upgrade()
                && helper.session.load(Ordering::SeqCst) == session
            {
                helper.turn_off();
            }
        });
        (self.changed)(Some(until_ms));
        Ok(until_ms)
    }

    /// Turns admin mode off: closing the pipe ends the helper.
    pub fn turn_off(&self) {
        let was = lock(&self.live).take();
        if was.is_some() {
            (self.changed)(None);
        }
    }
}

impl Elevator for AdminHelper {
    fn is_on(&self) -> bool {
        self.until_ms().is_some()
    }

    fn run(&self, request: AdminRequest) -> Result<AdminDone, IpcError> {
        self.turn_on()?;
        let mut live = lock(&self.live);
        let Some(on) = live.as_mut() else {
            return Err(stopped());
        };
        let id = on.next_id;
        on.next_id += 1;
        let reply = write_frame(&mut on.pipe, &request_message(id, &request))
            .and_then(|()| read_frame(&mut on.pipe));
        match reply {
            Ok(reply) if reply.id == id => read_reply(reply),
            _ => {
                // The helper is gone or garbled: admin mode is over.
                *live = None;
                drop(live);
                (self.changed)(None);
                Err(stopped())
            }
        }
    }
}
