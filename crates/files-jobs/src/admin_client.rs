//! Files' side of the elevated helper (DESIGN §7.4, D-17): started through UAC when a job
//! is told "Retry as admin" or admin mode is turned on, checked before it is trusted, and
//! stopped when admin mode ends; closing the pipe ends the helper.

use std::fs::File;
use std::hash::{BuildHasher, RandomState};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant};

use files_core::{ErrorCode, IpcError};
use files_ipc::{
    AdminDone, AdminRequest, pipe_name, read_frame, read_reply, request_message, sid_hash,
    verify_client, write_frame,
};
use files_win::{PipeListener, StartWindow};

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

/// A started helper: the pipe to it, and what must stay alive as long as it runs (its
/// process handle).
pub struct LaunchedHelper {
    pub pipe: File,
    pub keep: Box<dyn Send + Sync>,
}

/// How the app starts the helper: through UAC, checked ([`launch`]); tests put in their
/// own.
pub type Launcher = fn(&Path) -> Result<LaunchedHelper, IpcError>;

/// Starts the helper through UAC and connects to it, checked.
pub fn launch(exe: &Path) -> Result<LaunchedHelper, IpcError> {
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
    Ok(LaunchedHelper {
        pipe,
        keep: Box::new(child),
    })
}

/// A running helper.
struct Live {
    pipe: File,
    _keep: Box<dyn Send + Sync>,
    next_id: u64,
}

/// The elevated helper as the app runs it. A helper, once started (one UAC prompt), runs
/// for `admin.minutes` and serves every Retry as admin meanwhile; admin mode, which only
/// Ctrl+Shift+A turns on, also sends failures admin rights would fix to it at once.
pub struct AdminHelper {
    exe: PathBuf,
    minutes: AtomicU32,
    launcher: Launcher,
    /// When admin mode ends (ms since the epoch); 0 while it's off. Read without a lock,
    /// so nothing waits on a prompt or an elevated copy to learn it.
    mode_until: AtomicI64,
    /// When the running helper stops (ms since the epoch).
    helper_until: AtomicI64,
    /// The running helper, one request at a time.
    live: Mutex<Option<Live>>,
    /// Held while a helper starts, so two starts don't race; the prompt holds nothing else.
    starting: Mutex<()>,
    /// Rises with every helper started, so an old reaper leaves a new helper alone.
    session: AtomicU64,
    /// Told when admin mode changes: Some(end, ms since the epoch) on, None off.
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
        Self::with_launcher(exe, minutes, changed, launch)
    }

    /// As [`AdminHelper::new`], starting helpers with `launcher`.
    pub fn with_launcher(
        exe: PathBuf,
        minutes: u32,
        changed: impl Fn(Option<i64>) + Send + Sync + 'static,
        launcher: Launcher,
    ) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            exe,
            minutes: AtomicU32::new(minutes),
            launcher,
            mode_until: AtomicI64::new(0),
            helper_until: AtomicI64::new(0),
            live: Mutex::new(None),
            starting: Mutex::new(()),
            session: AtomicU64::new(0),
            changed: Box::new(changed),
            me: me.clone(),
        })
    }

    /// `[admin] minutes`, for the next start.
    pub fn set_minutes(&self, minutes: u32) {
        self.minutes.store(minutes, Ordering::Relaxed);
    }

    fn span_ms(&self) -> i64 {
        i64::from(self.minutes.load(Ordering::Relaxed).max(1)) * 60_000
    }

    /// When admin mode ends (ms since the epoch), or None while it's off.
    pub fn until_ms(&self) -> Option<i64> {
        let until = self.mode_until.load(Ordering::SeqCst);
        (until != 0).then_some(until)
    }

    /// A running helper, started if there is none: one UAC prompt, with no lock held but
    /// the one that keeps a second start from racing it.
    fn ensure_running(&self) -> Result<(), IpcError> {
        if lock(&self.live).is_some() {
            return Ok(());
        }
        // A bare name is looked for along the search path, where a planted files.exe could
        // be the program Windows runs elevated.
        if !self.exe.is_absolute() {
            return Err(IpcError::new(
                ErrorCode::Internal,
                "Files can't tell where its own program is, so it won't start the administrator helper.",
            ));
        }
        let _starting = lock(&self.starting);
        if lock(&self.live).is_some() {
            return Ok(());
        }
        let started = (self.launcher)(&self.exe)?;
        self.helper_until
            .store(now_ms() + self.span_ms(), Ordering::SeqCst);
        let session = self.session.fetch_add(1, Ordering::SeqCst) + 1;
        *lock(&self.live) = Some(Live {
            pipe: started.pipe,
            _keep: started.keep,
            next_id: 1,
        });
        self.reap_later(session);
        Ok(())
    }

    /// Stops the helper once its time is up, unless it was stopped and started again.
    fn reap_later(&self, session: u64) {
        let me = self.me.clone();
        thread::spawn(move || {
            loop {
                thread::sleep(Duration::from_secs(1));
                let Some(helper) = me.upgrade() else {
                    return;
                };
                if helper.session.load(Ordering::SeqCst) != session {
                    return;
                }
                if now_ms() >= helper.helper_until.load(Ordering::SeqCst) {
                    helper.turn_off();
                    return;
                }
            }
        });
    }

    /// Ctrl+Shift+A on: a running helper (one UAC prompt if there's none), and failures
    /// admin rights would fix go to it at once, for `admin.minutes`. When it ends.
    pub fn turn_on(&self) -> Result<i64, IpcError> {
        self.ensure_running()?;
        let until = now_ms() + self.span_ms();
        self.helper_until.fetch_max(until, Ordering::SeqCst);
        self.mode_until.store(until, Ordering::SeqCst);
        (self.changed)(Some(until));
        Ok(until)
    }

    /// Admin mode off, and the helper stops: closing its pipe ends it.
    pub fn turn_off(&self) {
        let was_on = self.mode_until.swap(0, Ordering::SeqCst) != 0;
        self.helper_until.store(0, Ordering::SeqCst);
        // A new session, so the reaper of this one stands down.
        self.session.fetch_add(1, Ordering::SeqCst);
        drop(lock(&self.live).take());
        if was_on {
            (self.changed)(None);
        }
    }
}

impl Elevator for AdminHelper {
    fn is_on(&self) -> bool {
        self.until_ms().is_some()
    }

    fn run(&self, request: AdminRequest) -> Result<AdminDone, IpcError> {
        self.ensure_running()?;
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
                // The helper is gone or garbled: it's over.
                drop(live);
                self.turn_off();
                Err(stopped())
            }
        }
    }
}
