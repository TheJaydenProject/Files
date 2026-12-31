//! The capture pipe (DESIGN §7.3): main pings and the helper answers; the helper sends the
//! tray's choices (`tray.action {action}`) and the capture keys it holds (`capture.keys`);
//! main pushes the capture settings (`settings.push`) and tells the helper when to exit.

use std::io;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use files_ipc::{Message, Peer, VERSION};

use crate::health::{Beat, Health, PING_EVERY};
#[cfg(test)]
use crate::{CaptureDone, CaptureKey, CaptureKind, Conflict, RemotePc};
use crate::{CaptureEvent, CaptureRequest, CaptureSettings, KeysReport, LinkTray, RecordingState};

/// CREATE_NO_WINDOW: the helper has no window, and never a console.
const NO_WINDOW: u32 = 0x0800_0000;
/// How long main waits for a helper it started to answer.
const STARTS_WITHIN: Duration = Duration::from_secs(5);

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A tray choice, as the helper sends it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayItem {
    /// "Show Files", or a click on the icon.
    Show,
    NewWindow,
    /// "Exit Files": main quits, then tells the helper to exit.
    Exit,
    /// Win+E, held by the tray (`wine.pressed`).
    WinE,
    /// "Disconnect": the PC viewing this one is let go.
    Disconnect,
    /// "Server mode: off", picked: server mode goes on.
    ServeOn,
    /// "Server mode: on", picked: server mode goes off.
    ServeOff,
    /// A PC under "Connect to", by its id.
    Connect(String),
    /// "Add a remote PC…": Connect… at Link.
    AddRemote,
    /// "Blank this PC's screen", picked: `blank.while_viewing` goes on.
    BlankOn,
    /// "Blank this PC's screen", checked and picked: it goes off.
    BlankOff,
    /// "Link settings…".
    LinkSettings,
}

impl TrayItem {
    /// Its name in `tray.action {action}`, and its menu entry's key.
    pub(crate) fn name(&self) -> &'static str {
        match self {
            TrayItem::Show => "show",
            TrayItem::NewWindow => "new-window",
            TrayItem::Exit => "exit",
            TrayItem::WinE => "win-e",
            TrayItem::Disconnect => "disconnect",
            TrayItem::ServeOn => "serve-on",
            TrayItem::ServeOff => "serve-off",
            TrayItem::Connect(_) => "connect",
            TrayItem::AddRemote => "add-remote",
            TrayItem::BlankOn => "blank-on",
            TrayItem::BlankOff => "blank-off",
            TrayItem::LinkSettings => "link-settings",
        }
    }

    /// The choice `name` names: not Win+E, a key rather than a choice, nor Connect, which
    /// needs the PC it connects to.
    pub(crate) fn named(name: &str) -> Option<TrayItem> {
        [
            TrayItem::Show,
            TrayItem::NewWindow,
            TrayItem::Exit,
            TrayItem::Disconnect,
            TrayItem::ServeOn,
            TrayItem::ServeOff,
            TrayItem::AddRemote,
            TrayItem::BlankOn,
            TrayItem::BlankOff,
            TrayItem::LinkSettings,
        ]
        .into_iter()
        .find(|item| item.name() == name)
    }

    /// The choice a `tray.action` body names.
    fn of_body(body: &serde_json::Value) -> Option<TrayItem> {
        let action = body.get("action").and_then(serde_json::Value::as_str)?;
        if action == "connect" {
            let target = body.get("target").and_then(serde_json::Value::as_str)?;
            return (!target.is_empty()).then(|| TrayItem::Connect(target.to_owned()));
        }
        TrayItem::named(action)
    }
}

fn message(id: u64, kind: &str, body: serde_json::Value) -> Message {
    Message {
        v: VERSION,
        id,
        kind: kind.to_owned(),
        body,
    }
}

/// What the helper does with main's messages.
#[derive(Clone)]
pub struct HelperCalls {
    /// Main says to exit.
    pub on_exit: Arc<dyn Fn() + Send + Sync>,
    /// Main says whether to hold Win+E.
    pub on_hold: Arc<dyn Fn(bool) + Send + Sync>,
    /// Main pushes the capture settings (on connecting, and after every change).
    pub on_settings: Arc<dyn Fn(CaptureSettings) + Send + Sync>,
    /// Main asks for a capture (a palette command); why it can't be taken now (another
    /// runs), which main hears as how the capture ended.
    pub on_capture: Arc<dyn Fn(CaptureRequest) -> Option<String> + Send + Sync>,
    /// Main asks the running recording to stop, keeping it ("Stop it and exit").
    pub on_stop_recording: Arc<dyn Fn() + Send + Sync>,
    /// Main pushes what the tray shows of Link (on connecting, and after every change).
    pub on_link: Arc<dyn Fn(LinkTray) + Send + Sync>,
    /// Main turns the tray's Keep awake on or off (`--tray keep-awake-on`).
    pub on_awake: Arc<dyn Fn(bool) + Send + Sync>,
    /// A main connected (true), or the one connected went (false).
    pub on_main: Arc<dyn Fn(bool) + Send + Sync>,
}

impl Default for HelperCalls {
    fn default() -> Self {
        Self {
            on_exit: Arc::new(|| {}),
            on_hold: Arc::new(|_| {}),
            on_settings: Arc::new(|_| {}),
            on_capture: Arc::new(|_| None),
            on_stop_recording: Arc::new(|| {}),
            on_link: Arc::new(|_| {}),
            on_awake: Arc::new(|_| {}),
            on_main: Arc::new(|_| {}),
        }
    }
}

/// What a main that connects is told first: whether a recording runs, the keys held, and
/// how captures ended while no main was connected, with their regions for "the last
/// region" (B-C1, B-1).
#[derive(Default)]
struct Replay {
    recording: RecordingState,
    keys: Option<KeysReport>,
    missed: Vec<CaptureEvent>,
}

/// The most capture ends kept for a main to come; older ones go first.
const MOST_MISSED: usize = 20;

/// A capture's end as the message main hears (`capture.done`, `capture.failed`).
fn capture_message(event: &CaptureEvent) -> Message {
    match event {
        CaptureEvent::Done(done) => message(
            0,
            "capture.done",
            serde_json::to_value(done).unwrap_or_default(),
        ),
        CaptureEvent::Failed(reason) => {
            message(0, "capture.failed", serde_json::json!({ "reason": reason }))
        }
    }
}

/// The helper's end: answers main's pings, and passes tray choices to the main connected
/// now.
#[derive(Clone, Default)]
pub struct HelperEnd {
    /// The main connected now, and its process.
    main: Arc<Mutex<Option<(Peer, u32)>>>,
    /// What the next main to connect is told first. Locked after `main`, never before.
    replay: Arc<Mutex<Replay>>,
}

impl HelperEnd {
    /// Serves main's connections to `pipe`, one at a time, on a thread of its own; `calls`
    /// say what each of main's messages does.
    pub fn serve(pipe: &str, calls: HelperCalls) -> io::Result<HelperEnd> {
        let mut listener = files_win::pipe_server(pipe)?;
        let end = HelperEnd::default();
        let (connected, pipe) = (Arc::clone(&end.main), pipe.to_owned());
        let replay = Arc::clone(&end.replay);
        thread::spawn(move || {
            loop {
                if let Ok(client) = listener.accept() {
                    let main_pid = files_win::pipe_client_pid(&client).unwrap_or(0);
                    let (gone, hear_gone) = mpsc::channel();
                    let on_main = Arc::clone(&calls.on_main);
                    let calls = calls.clone();
                    let peer = Peer::start(
                        client,
                        move |peer, m| match m.kind.as_str() {
                            "ping" => {
                                let _ = peer.send(&message(m.id, "pong", serde_json::Value::Null));
                            }
                            "exit" => (calls.on_exit)(),
                            "hotkeys.win_e" => {
                                (calls.on_hold)(
                                    m.body.get("hold").and_then(serde_json::Value::as_bool)
                                        == Some(true),
                                );
                            }
                            // Either part, or both: the captures' settings, Link's for the tray.
                            "settings.push" => {
                                if let Some(captures) = m.body.get("captures")
                                    && let Ok(settings) = serde_json::from_value(captures.clone())
                                {
                                    (calls.on_settings)(settings);
                                }
                                if let Some(link) = m.body.get("link")
                                    && let Ok(link) = serde_json::from_value(link.clone())
                                {
                                    (calls.on_link)(link);
                                }
                            }
                            "awake.set" => (calls.on_awake)(
                                m.body.get("on").and_then(serde_json::Value::as_bool) == Some(true),
                            ),
                            "capture.start" => {
                                if let Ok(request) = serde_json::from_value(m.body)
                                    && let Some(reason) = (calls.on_capture)(request)
                                {
                                    let refused = CaptureEvent::Failed(reason);
                                    let _ = peer.send(&capture_message(&refused));
                                }
                            }
                            "recording.stop" => (calls.on_stop_recording)(),
                            // Unknown kinds are left alone (DESIGN §10: logged and ignored).
                            _ => {}
                        },
                        move || {
                            let _ = gone.send(());
                        },
                    );
                    {
                        // Told under the lock that send_* take first, so nothing sent
                        // meanwhile lands before it or is lost.
                        let mut main = lock(&connected);
                        let mut told = lock(&replay);
                        let mut first = vec![message(
                            0,
                            "recording.state",
                            serde_json::to_value(told.recording).unwrap_or_default(),
                        )];
                        if let Some(keys) = &told.keys {
                            first.push(message(0, "capture.keys", keys.to_json()));
                        }
                        first.extend(told.missed.drain(..).map(|event| capture_message(&event)));
                        drop(told);
                        for sent in &first {
                            let _ = peer.send(sent);
                        }
                        *main = Some((peer, main_pid));
                    }
                    on_main(true);
                    let _ = hear_gone.recv();
                    *lock(&connected) = None;
                    on_main(false);
                }
                // One main at a time: the next listener once this one has gone.
                listener = files_ipc::listen_again(&pipe);
            }
        });
        Ok(end)
    }

    /// Passes `item` to main; false when no main is connected.
    pub fn send(&self, item: TrayItem) -> bool {
        let sent = match &item {
            TrayItem::WinE => message(0, "wine.pressed", serde_json::Value::Null),
            TrayItem::Connect(target) => message(
                0,
                "tray.action",
                serde_json::json!({ "action": item.name(), "target": target }),
            ),
            _ => message(
                0,
                "tray.action",
                serde_json::json!({ "action": item.name() }),
            ),
        };
        self.send_message(&sent, true)
    }

    /// Tells main whether the tray holds Win+E now (`hotkeys.status`).
    pub fn send_held(&self, held: bool) -> bool {
        self.send_message(
            &message(0, "hotkeys.status", serde_json::json!({ "held": held })),
            true,
        )
    }

    /// Tells main which capture keys the helper holds (`capture.keys`); a main that
    /// connects later hears the last report.
    pub fn send_keys(&self, report: &KeysReport) -> bool {
        lock(&self.replay).keys = Some(report.clone());
        self.send_message(&message(0, "capture.keys", report.to_json()), false)
    }

    /// Tells main how a capture ended (`capture.done`, `capture.failed`); with no main
    /// connected, the next one to connect hears it (B-1).
    pub fn send_capture(&self, event: &CaptureEvent) -> bool {
        let main = lock(&self.main);
        if let Some((peer, _)) = main.as_ref()
            && peer.send(&capture_message(event)).is_ok()
        {
            return true;
        }
        let mut replay = lock(&self.replay);
        if replay.missed.len() >= MOST_MISSED {
            replay.missed.remove(0);
        }
        replay.missed.push(event.clone());
        false
    }

    /// Lets go of the main connected now, as a helper that ends does.
    pub fn disconnect(&self) {
        if let Some((peer, _)) = lock(&self.main).as_ref() {
            peer.close();
        }
    }

    /// Tells main whether a recording runs, and is paused (`recording.state`); a main
    /// that connects later hears it first.
    pub fn send_recording(&self, state: RecordingState) -> bool {
        lock(&self.replay).recording = state;
        self.send_message(
            &message(
                0,
                "recording.state",
                serde_json::to_value(state).unwrap_or_default(),
            ),
            false,
        )
    }

    /// `brings_forward`: a tray click or Win+E gave the helper the right to bring a
    /// window to the front, and main opens the window, so it gets the right too.
    fn send_message(&self, sent: &Message, brings_forward: bool) -> bool {
        lock(&self.main).as_ref().is_some_and(|(peer, main_pid)| {
            if brings_forward && *main_pid != 0 {
                files_win::allow_set_foreground(*main_pid);
            }
            peer.send(sent).is_ok()
        })
    }
}

/// What main does with the helper's messages.
pub struct MainCalls {
    pub on_pong: Box<dyn Fn() + Send>,
    /// A tray choice, or a Win+E press.
    pub on_tray: Box<dyn Fn(TrayItem) + Send>,
    /// Whether the tray holds Win+E now.
    pub on_held: Box<dyn Fn(bool) + Send>,
    /// The capture keys the helper holds now.
    pub on_keys: Box<dyn Fn(KeysReport) + Send>,
    /// How a capture ended.
    pub on_capture: Box<dyn Fn(CaptureEvent) + Send>,
    /// Whether a recording runs, and is paused.
    pub on_recording: Box<dyn Fn(RecordingState) + Send>,
    /// Runs once the helper has gone.
    pub on_closed: Box<dyn FnOnce() + Send>,
}

impl Default for MainCalls {
    fn default() -> Self {
        Self {
            on_pong: Box::new(|| {}),
            on_tray: Box::new(|_| {}),
            on_held: Box::new(|_| {}),
            on_keys: Box::new(|_| {}),
            on_capture: Box::new(|_| {}),
            on_recording: Box::new(|_| {}),
            on_closed: Box::new(|| {}),
        }
    }
}

/// Main's end of the capture pipe.
#[derive(Clone)]
pub struct MainEnd {
    peer: Peer,
    helper_pid: u32,
}

impl MainEnd {
    /// Connects to the helper serving `pipe`; `calls` say what each of its messages does.
    pub fn connect(pipe: &str, calls: MainCalls) -> io::Result<MainEnd> {
        let client = files_win::pipe_client(pipe)?;
        // Only a helper running as this user: another account could take the name first.
        let helper_pid = files_ipc::same_user_server(&client)?;
        let MainCalls {
            on_pong,
            on_tray,
            on_held,
            on_keys,
            on_capture,
            on_recording,
            on_closed,
        } = calls;
        let peer = Peer::start(
            client,
            move |_, m| match m.kind.as_str() {
                "pong" => on_pong(),
                "tray.action" => {
                    if let Some(item) = TrayItem::of_body(&m.body) {
                        on_tray(item);
                    }
                }
                "wine.pressed" => on_tray(TrayItem::WinE),
                "hotkeys.status" => {
                    on_held(m.body.get("held").and_then(serde_json::Value::as_bool) == Some(true));
                }
                "capture.keys" => {
                    if let Some(report) = KeysReport::from_json(&m.body) {
                        on_keys(report);
                    }
                }
                "capture.done" => {
                    if let Ok(done) = serde_json::from_value(m.body) {
                        on_capture(CaptureEvent::Done(done));
                    }
                }
                "capture.failed" => {
                    let reason = m.body.get("reason").and_then(serde_json::Value::as_str);
                    on_capture(CaptureEvent::Failed(reason.unwrap_or_default().to_owned()));
                }
                "recording.state" => {
                    if let Ok(state) = serde_json::from_value(m.body) {
                        on_recording(state);
                    }
                }
                _ => {}
            },
            on_closed,
        );
        Ok(MainEnd { peer, helper_pid })
    }

    /// Asks the helper for a capture. The region picker takes the keyboard: the helper may
    /// bring its window to the front, which a palette command gave main the right to do,
    /// not the helper (A-13).
    pub fn start_capture(&self, request: &CaptureRequest) -> io::Result<()> {
        if self.helper_pid != 0 {
            files_win::allow_set_foreground(self.helper_pid);
        }
        let body = serde_json::to_value(request).map_err(io::Error::other)?;
        self.peer.send(&message(1, "capture.start", body))
    }

    /// Asks the running recording to stop, keeping it.
    pub fn stop_recording(&self) -> io::Result<()> {
        self.peer
            .send(&message(1, "recording.stop", serde_json::Value::Null))
    }

    /// Asks the helper to hold Win+E, or to let it go.
    pub fn hold_win_e(&self, hold: bool) -> io::Result<()> {
        self.peer.send(&message(
            1,
            "hotkeys.win_e",
            serde_json::json!({ "hold": hold }),
        ))
    }

    /// Tells the helper the capture settings to work by.
    pub fn push_settings(&self, settings: &CaptureSettings) -> io::Result<()> {
        let captures = serde_json::to_value(settings).map_err(io::Error::other)?;
        self.peer.send(&message(
            1,
            "settings.push",
            serde_json::json!({ "captures": captures }),
        ))
    }

    /// Tells the helper what the tray shows of Link.
    pub fn push_link(&self, link: &LinkTray) -> io::Result<()> {
        let link = serde_json::to_value(link).map_err(io::Error::other)?;
        self.peer.send(&message(
            1,
            "settings.push",
            serde_json::json!({ "link": link }),
        ))
    }

    /// Turns the tray's Keep awake on or off.
    pub fn set_awake(&self, on: bool) -> io::Result<()> {
        self.peer
            .send(&message(1, "awake.set", serde_json::json!({ "on": on })))
    }

    pub fn ping(&self) -> io::Result<()> {
        self.peer.send(&message(1, "ping", serde_json::Value::Null))
    }

    /// Tells the helper to exit.
    pub fn tell_exit(&self) -> io::Result<()> {
        self.peer.send(&message(1, "exit", serde_json::Value::Null))
    }

    /// The helper's process, as the pipe names it; 0 when it couldn't tell.
    pub fn helper_pid(&self) -> u32 {
        self.helper_pid
    }

    fn close(&self) {
        self.peer.close();
    }
}

/// How main starts a helper: this program, `--capture`, serving `pipe`.
#[derive(Debug, Clone)]
pub struct HelperLaunch {
    pub files_exe: PathBuf,
    pub pipe: String,
}

/// What main does with what the helper it watches says.
#[derive(Clone)]
pub struct SupervisorCalls {
    /// A tray choice, or a Win+E press.
    pub on_tray: Arc<dyn Fn(TrayItem) + Send + Sync>,
    /// Whether the tray holds Win+E now.
    pub on_held: Arc<dyn Fn(bool) + Send + Sync>,
    /// The capture keys the helper holds now.
    pub on_keys: Arc<dyn Fn(KeysReport) + Send + Sync>,
    /// How a capture ended.
    pub on_capture: Arc<dyn Fn(CaptureEvent) + Send + Sync>,
    /// Whether a recording runs, and is paused.
    pub on_recording: Arc<dyn Fn(RecordingState) + Send + Sync>,
    /// The helper stopped answering and another was started.
    pub on_restart: Arc<dyn Fn() + Send + Sync>,
    /// The helper went (its link closed, or it was ended for not answering): what it said
    /// of a recording or its keys no longer holds (B-I1).
    pub on_gone: Arc<dyn Fn() + Send + Sync>,
}

impl Default for SupervisorCalls {
    fn default() -> Self {
        Self {
            on_tray: Arc::new(|_| {}),
            on_held: Arc::new(|_| {}),
            on_keys: Arc::new(|_| {}),
            on_capture: Arc::new(|_| {}),
            on_recording: Arc::new(|_| {}),
            on_restart: Arc::new(|| {}),
            on_gone: Arc::new(|| {}),
        }
    }
}

/// Why main couldn't ask the helper for a capture.
#[derive(Debug)]
pub enum CaptureRefusal {
    /// No helper is connected.
    NotRunning,
    /// The helper's pipe refused the message.
    NoAnswer(io::Error),
}

impl std::fmt::Display for CaptureRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Part II's two failures, with Files' name.
        match self {
            CaptureRefusal::NotRunning => f.write_str(
                "Capture mode is not running. Turn on the keys in Settings, Captures (Files starts it with them), or start files.exe --capture",
            ),
            CaptureRefusal::NoAnswer(e) => {
                write!(f, "Capture mode did not answer: {e}. Start files.exe --capture")
            }
        }
    }
}

/// Keeps the resident helper running for main (DESIGN §6.1).
pub struct Supervisor {
    shared: Arc<Shared>,
}

struct Shared {
    link: Mutex<Option<MainEnd>>,
    health: Mutex<Health>,
    stopped: AtomicBool,
    /// Whether the helper should hold Win+E: told to every helper connected.
    hold_win_e: AtomicBool,
    /// The capture settings: pushed to every helper connected.
    settings: Mutex<Option<CaptureSettings>>,
    /// What the tray shows of Link: pushed to every helper connected.
    link_tray: Mutex<Option<LinkTray>>,
}

/// Watches the helper on a thread of its own: connects, starting one when none runs;
/// pings every 10 s; after three missed pings ends it and starts another, then calls
/// `on_restart`. What the helper says goes to `calls`.
pub fn supervise(launch: HelperLaunch, calls: SupervisorCalls) -> Supervisor {
    let shared = Arc::new(Shared {
        link: Mutex::new(None),
        health: Mutex::new(Health::default()),
        stopped: AtomicBool::new(false),
        hold_win_e: AtomicBool::new(false),
        settings: Mutex::new(None),
        link_tray: Mutex::new(None),
    });
    let watching = Arc::clone(&shared);
    thread::spawn(move || {
        let mut next_beat = Instant::now() + PING_EVERY;
        while !watching.stopped.load(Ordering::SeqCst) {
            if lock(&watching.link).is_none() {
                match connect_or_start(&launch, &watching, &calls) {
                    Some(end) => {
                        // Never a "let go" here: a helper may hold Win+E for an Explorer
                        // that ignores it; only restarting Explorer lets go.
                        if watching.hold_win_e.load(Ordering::SeqCst) {
                            let _ = end.hold_win_e(true);
                        }
                        if let Some(settings) = lock(&watching.settings).as_ref() {
                            let _ = end.push_settings(settings);
                        }
                        if let Some(link) = lock(&watching.link_tray).as_ref() {
                            let _ = end.push_link(link);
                        }
                        *lock(&watching.link) = Some(end);
                    }
                    None => {
                        thread::sleep(PING_EVERY);
                        continue;
                    }
                }
            }
            thread::sleep(Duration::from_millis(250));
            if Instant::now() < next_beat {
                continue;
            }
            next_beat = Instant::now() + PING_EVERY;
            let beat = lock(&watching.health).beat();
            let link = lock(&watching.link).clone();
            match (beat, link) {
                (Beat::Ping, Some(end)) => {
                    let _ = end.ping();
                }
                (Beat::Restart, Some(end)) => {
                    end.close();
                    if end.helper_pid() != 0 {
                        let _ = files_win::terminate_process(end.helper_pid());
                    }
                    *lock(&watching.link) = None;
                    (calls.on_gone)();
                    if !watching.stopped.load(Ordering::SeqCst) {
                        (calls.on_restart)();
                    }
                }
                (_, None) => {}
            }
        }
    });
    Supervisor { shared }
}

/// Connects to the running helper, or starts one and connects once it answers.
fn connect_or_start(
    launch: &HelperLaunch,
    shared: &Arc<Shared>,
    calls: &SupervisorCalls,
) -> Option<MainEnd> {
    let connect = || {
        let (pongs, closed) = (Arc::clone(shared), Arc::clone(shared));
        let (tray, held, keys, captured, recording, gone) = (
            Arc::clone(&calls.on_tray),
            Arc::clone(&calls.on_held),
            Arc::clone(&calls.on_keys),
            Arc::clone(&calls.on_capture),
            Arc::clone(&calls.on_recording),
            Arc::clone(&calls.on_gone),
        );
        MainEnd::connect(
            &launch.pipe,
            MainCalls {
                on_pong: Box::new(move || lock(&pongs.health).pong()),
                on_tray: Box::new(move |item| tray(item)),
                on_held: Box::new(move |is_held| held(is_held)),
                on_keys: Box::new(move |report| keys(report)),
                on_capture: Box::new(move |event| captured(event)),
                on_recording: Box::new(move |state| recording(state)),
                on_closed: Box::new(move || {
                    drop(lock(&closed.link).take());
                    gone();
                }),
            },
        )
    };
    if let Ok(end) = connect() {
        return Some(end);
    }
    Command::new(&launch.files_exe)
        .arg("--capture")
        .creation_flags(NO_WINDOW)
        .spawn()
        .ok()?;
    let deadline = Instant::now() + STARTS_WITHIN;
    while Instant::now() < deadline {
        thread::sleep(Duration::from_millis(100));
        if let Ok(end) = connect() {
            return Some(end);
        }
    }
    None
}

impl Supervisor {
    /// Whether a helper is connected now, so its tray icon is there.
    pub fn is_connected(&self) -> bool {
        lock(&self.shared.link).is_some()
    }

    /// Whether the helper should hold Win+E, now and after any restart.
    pub fn hold_win_e(&self, hold: bool) {
        self.shared.hold_win_e.store(hold, Ordering::SeqCst);
        if let Some(end) = lock(&self.shared.link).as_ref() {
            let _ = end.hold_win_e(hold);
        }
    }

    /// The capture settings the helper works by, now and after any restart.
    pub fn push_settings(&self, settings: CaptureSettings) {
        // Kept first: a helper connecting meanwhile gets them from the watch thread.
        *lock(&self.shared.settings) = Some(settings.clone());
        if let Some(end) = lock(&self.shared.link).as_ref() {
            let _ = end.push_settings(&settings);
        }
    }

    /// What the tray shows of Link, now and after any restart; unchanged, nothing is sent.
    pub fn push_link(&self, link: LinkTray) {
        {
            let mut kept = lock(&self.shared.link_tray);
            if kept.as_ref() == Some(&link) {
                return;
            }
            *kept = Some(link.clone());
        }
        if let Some(end) = lock(&self.shared.link).as_ref() {
            let _ = end.push_link(&link);
        }
    }

    /// Turns the tray's Keep awake on or off.
    pub fn set_awake(&self, on: bool) -> Result<(), CaptureRefusal> {
        let link = lock(&self.shared.link).clone();
        let end = link.ok_or(CaptureRefusal::NotRunning)?;
        end.set_awake(on).map_err(CaptureRefusal::NoAnswer)
    }

    /// Asks the helper for a capture; how it ends comes to `on_capture`.
    pub fn start_capture(&self, request: &CaptureRequest) -> Result<(), CaptureRefusal> {
        let link = lock(&self.shared.link).clone();
        let end = link.ok_or(CaptureRefusal::NotRunning)?;
        end.start_capture(request).map_err(CaptureRefusal::NoAnswer)
    }

    /// Asks the running recording to stop, keeping it.
    pub fn stop_recording(&self) -> Result<(), CaptureRefusal> {
        let link = lock(&self.shared.link).clone();
        let end = link.ok_or(CaptureRefusal::NotRunning)?;
        end.stop_recording().map_err(CaptureRefusal::NoAnswer)
    }

    /// Stops watching; the helper is told to exit when `helper_exits`, and otherwise left
    /// running, resident.
    pub fn stop(&self, helper_exits: bool) {
        self.shared.stopped.store(true, Ordering::SeqCst);
        if let Some(end) = lock(&self.shared.link).take() {
            if helper_exits {
                let _ = end.tell_exit();
            }
            end.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    fn pipe(test: &str) -> String {
        format!(
            r"\\.\pipe\io.github.thejaydenproject.files.test-{test}-{}",
            std::process::id()
        )
    }

    /// Waits until the helper counts `main` as connected, sending `item` until it goes.
    fn send_when_connected(helper: &HelperEnd, item: TrayItem) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !helper.send(item.clone()) {
            assert!(Instant::now() < deadline, "main never counted as connected");
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn tray_action_reaches_main() {
        let name = pipe("tray");
        let helper = HelperEnd::serve(&name, HelperCalls::default()).unwrap();
        assert!(!helper.send(TrayItem::Show), "no main connected yet");
        let (tray_heard, hear_tray) = mpsc::channel();
        let (pong_heard, hear_pong) = mpsc::channel();
        let main = MainEnd::connect(
            &name,
            MainCalls {
                on_pong: Box::new(move || pong_heard.send(()).unwrap()),
                on_tray: Box::new(move |item| tray_heard.send(item).unwrap()),
                ..MainCalls::default()
            },
        )
        .unwrap();
        assert_eq!(main.helper_pid(), std::process::id());
        let wait = Duration::from_secs(5);
        send_when_connected(&helper, TrayItem::NewWindow);
        assert_eq!(hear_tray.recv_timeout(wait).unwrap(), TrayItem::NewWindow);
        main.ping().unwrap();
        hear_pong
            .recv_timeout(wait)
            .expect("the helper answers a ping");
    }

    #[test]
    fn link_tray_choices_reach_main_with_their_target() {
        let name = pipe("link-tray");
        let helper = HelperEnd::serve(&name, HelperCalls::default()).unwrap();
        let (tray_heard, hear_tray) = mpsc::channel();
        let _main = MainEnd::connect(
            &name,
            MainCalls {
                on_tray: Box::new(move |item| tray_heard.send(item).unwrap()),
                ..MainCalls::default()
            },
        )
        .unwrap();
        let wait = Duration::from_secs(5);
        send_when_connected(&helper, TrayItem::ServeOn);
        assert_eq!(hear_tray.recv_timeout(wait).unwrap(), TrayItem::ServeOn);
        for item in [
            TrayItem::Connect("abcd2345efgh6789".into()),
            TrayItem::Disconnect,
            TrayItem::ServeOff,
            TrayItem::AddRemote,
            TrayItem::BlankOn,
            TrayItem::BlankOff,
            TrayItem::LinkSettings,
        ] {
            assert!(helper.send(item.clone()));
            assert_eq!(hear_tray.recv_timeout(wait).unwrap(), item);
        }
    }

    #[test]
    fn link_state_and_keep_awake_reach_the_helper() {
        let name = pipe("link-push");
        let (link_heard, hear_link) = mpsc::channel();
        let (awake_heard, hear_awake) = mpsc::channel();
        let (main_heard, hear_main) = mpsc::channel();
        let (link_heard, awake_heard, main_heard) = (
            Mutex::new(link_heard),
            Mutex::new(awake_heard),
            Mutex::new(main_heard),
        );
        let _helper = HelperEnd::serve(
            &name,
            HelperCalls {
                on_link: Arc::new(move |link| lock(&link_heard).send(link).unwrap()),
                on_awake: Arc::new(move |on| lock(&awake_heard).send(on).unwrap()),
                on_main: Arc::new(move |is_there| lock(&main_heard).send(is_there).unwrap()),
                ..HelperCalls::default()
            },
        )
        .unwrap();
        let main = MainEnd::connect(&name, MainCalls::default()).unwrap();
        let wait = Duration::from_secs(5);
        assert!(hear_main.recv_timeout(wait).unwrap(), "main came");
        let link = LinkTray {
            serve: true,
            viewer: Some("laptop".into()),
            remotes: vec![RemotePc {
                name: "Study".into(),
                id: "abcd2345efgh6789".into(),
            }],
            online: vec!["zzzz2345efgh6789".into()],
            blank: true,
            awake_hours: 3,
            awake_with_server: true,
        };
        main.push_link(&link).unwrap();
        assert_eq!(hear_link.recv_timeout(wait).unwrap(), link);
        main.set_awake(true).unwrap();
        assert!(hear_awake.recv_timeout(wait).unwrap());
        main.close();
        assert!(!hear_main.recv_timeout(wait).unwrap(), "main went");
    }

    #[test]
    fn main_tells_the_helper_to_exit() {
        let name = pipe("exit");
        let (exit_heard, hear_exit) = mpsc::channel();
        let exit_heard = Mutex::new(exit_heard);
        let _helper = HelperEnd::serve(
            &name,
            HelperCalls {
                on_exit: Arc::new(move || lock(&exit_heard).send(()).unwrap()),
                ..HelperCalls::default()
            },
        )
        .unwrap();
        let main = MainEnd::connect(&name, MainCalls::default()).unwrap();
        main.tell_exit().unwrap();
        hear_exit
            .recv_timeout(Duration::from_secs(5))
            .expect("the helper hears exit");
    }

    #[test]
    fn settings_reach_the_helper_and_its_keys_reach_main() {
        let name = pipe("keys");
        let (settings_heard, hear_settings) = mpsc::channel();
        let settings_heard = Mutex::new(settings_heard);
        let helper = HelperEnd::serve(
            &name,
            HelperCalls {
                on_settings: Arc::new(move |settings| {
                    lock(&settings_heard).send(settings).unwrap()
                }),
                ..HelperCalls::default()
            },
        )
        .unwrap();
        let (keys_heard, hear_keys) = mpsc::channel();
        let main = MainEnd::connect(
            &name,
            MainCalls {
                on_keys: Box::new(move |report| keys_heard.send(report).unwrap()),
                ..MainCalls::default()
            },
        )
        .unwrap();
        let wait = Duration::from_secs(5);
        let pushed = CaptureSettings {
            keys: false,
            snip: true,
            folder: r"D:\Shots".into(),
            ..CaptureSettings::default()
        };
        main.push_settings(&pushed).unwrap();
        assert_eq!(hear_settings.recv_timeout(wait).unwrap(), pushed);
        let report = KeysReport {
            held: vec![CaptureKey::Screen, CaptureKey::Region],
            failed: vec![(CaptureKey::Snip, Some("File Explorer".into()))],
            conflicts: vec![
                Conflict::ShareXRunning,
                Conflict::OtherHolder("Greenshot".into()),
            ],
        };
        let deadline = Instant::now() + wait;
        while !helper.send_keys(&report) {
            assert!(Instant::now() < deadline, "main never counted as connected");
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(hear_keys.recv_timeout(wait).unwrap(), report);
    }

    #[test]
    fn a_capture_asked_for_reaches_the_helper_and_its_end_reaches_main() {
        let name = pipe("capture");
        let (asked, hear_asked) = mpsc::channel();
        let asked = Mutex::new(asked);
        let helper = HelperEnd::serve(
            &name,
            HelperCalls {
                on_capture: Arc::new(move |request| {
                    lock(&asked).send(request).unwrap();
                    None
                }),
                ..HelperCalls::default()
            },
        )
        .unwrap();
        let (ended, hear_ended) = mpsc::channel();
        let main = MainEnd::connect(
            &name,
            MainCalls {
                on_capture: Box::new(move |event| ended.send(event).unwrap()),
                ..MainCalls::default()
            },
        )
        .unwrap();
        let wait = Duration::from_secs(5);
        let request = CaptureRequest {
            kind: CaptureKind::Region,
            region: Some([-1920, 40, 640, 480]),
            delay_ms: 150,
            size: None,
        };
        main.start_capture(&request).unwrap();
        assert_eq!(hear_asked.recv_timeout(wait).unwrap(), request);
        let done = CaptureEvent::Done(CaptureDone {
            path: r"C:\Users\me\Pictures\Captures\2026-12\2026-12-30 10-00-00.png".into(),
            kind: CaptureKind::Region,
            bytes: 12_345,
            region: Some([-1920, 40, 640, 480]),
            screens: Vec::new(),
            note: None,
        });
        // Once main counts as connected: an end sent before that waits for the next main,
        // so sending it again would be heard twice.
        let deadline = Instant::now() + wait;
        while !helper.send_held(false) {
            assert!(Instant::now() < deadline, "main never counted as connected");
            thread::sleep(Duration::from_millis(10));
        }
        assert!(helper.send_capture(&done));
        assert_eq!(hear_ended.recv_timeout(wait).unwrap(), done);
        let failed = CaptureEvent::Failed("Windows gave no picture of it in time.".into());
        assert!(helper.send_capture(&failed));
        assert_eq!(hear_ended.recv_timeout(wait).unwrap(), failed);
    }

    #[test]
    fn a_recording_tells_main_and_main_can_stop_it() {
        let name = pipe("recording");
        let (stop_heard, hear_stop) = mpsc::channel();
        let stop_heard = Mutex::new(stop_heard);
        let helper = HelperEnd::serve(
            &name,
            HelperCalls {
                on_stop_recording: Arc::new(move || lock(&stop_heard).send(()).unwrap()),
                ..HelperCalls::default()
            },
        )
        .unwrap();
        let (state_heard, hear_state) = mpsc::channel();
        let main = MainEnd::connect(
            &name,
            MainCalls {
                on_recording: Box::new(move |state| state_heard.send(state).unwrap()),
                ..MainCalls::default()
            },
        )
        .unwrap();
        let wait = Duration::from_secs(5);
        let deadline = Instant::now() + wait;
        let paused = RecordingState {
            running: true,
            paused: true,
        };
        while !helper.send_recording(paused) {
            assert!(Instant::now() < deadline, "main never counted as connected");
            thread::sleep(Duration::from_millis(10));
        }
        // A main that connects may first hear the state as it stood then.
        let mut heard = hear_state.recv_timeout(wait).unwrap();
        if heard != paused {
            heard = hear_state.recv_timeout(wait).unwrap();
        }
        assert_eq!(heard, paused);
        main.stop_recording().unwrap();
        hear_stop
            .recv_timeout(wait)
            .expect("the helper hears the stop");
    }

    #[test]
    fn a_capture_the_helper_cant_take_is_answered_as_failed() {
        // A palette capture asked for while another runs: main hears why (A-M12).
        let name = pipe("busy");
        let busy = "Another capture is running. Try again once it ends.";
        let _helper = HelperEnd::serve(
            &name,
            HelperCalls {
                on_capture: Arc::new(move |_| Some(busy.to_owned())),
                ..HelperCalls::default()
            },
        )
        .unwrap();
        let (ended, hear_ended) = mpsc::channel();
        let main = MainEnd::connect(
            &name,
            MainCalls {
                on_capture: Box::new(move |event| ended.send(event).unwrap()),
                ..MainCalls::default()
            },
        )
        .unwrap();
        let still = CaptureRequest {
            kind: CaptureKind::Screen,
            region: None,
            delay_ms: 0,
            size: None,
        };
        main.start_capture(&still).unwrap();
        assert_eq!(
            hear_ended.recv_timeout(Duration::from_secs(5)).unwrap(),
            CaptureEvent::Failed(busy.into())
        );
    }

    #[test]
    fn a_main_that_connects_later_hears_what_it_missed() {
        // A main started during a recording, or after captures ended with no window open,
        // hears the recording, the keys held, and how those captures ended (with their
        // regions, for "the last region") (B-C1, B-1).
        let name = pipe("missed");
        let helper = HelperEnd::serve(&name, HelperCalls::default()).unwrap();
        let running = RecordingState {
            running: true,
            paused: false,
        };
        assert!(!helper.send_recording(running), "no main yet");
        let report = KeysReport {
            held: vec![CaptureKey::Screen],
            failed: Vec::new(),
            conflicts: Vec::new(),
        };
        assert!(!helper.send_keys(&report));
        let done = CaptureEvent::Done(CaptureDone {
            path: r"C:\Users\me\Pictures\Captures\2026-12\2026-12-30 10-00-00.png".into(),
            kind: CaptureKind::Region,
            bytes: 1,
            region: Some([0, 0, 640, 480]),
            screens: Vec::new(),
            note: None,
        });
        assert!(!helper.send_capture(&done));
        let (states, hear_state) = mpsc::channel();
        let (keys, hear_keys) = mpsc::channel();
        let (ended, hear_ended) = mpsc::channel();
        let _main = MainEnd::connect(
            &name,
            MainCalls {
                on_recording: Box::new(move |state| states.send(state).unwrap()),
                on_keys: Box::new(move |report| keys.send(report).unwrap()),
                on_capture: Box::new(move |event| ended.send(event).unwrap()),
                ..MainCalls::default()
            },
        )
        .unwrap();
        let wait = Duration::from_secs(5);
        assert_eq!(hear_state.recv_timeout(wait).unwrap(), running);
        assert_eq!(hear_keys.recv_timeout(wait).unwrap(), report);
        assert_eq!(hear_ended.recv_timeout(wait).unwrap(), done);
    }

    #[test]
    fn main_hears_when_the_helper_goes() {
        // A helper that dies mid-recording (a driver reset, Task Manager) mustn't leave
        // main believing a recording runs: main hears the link close (B-I1).
        let name = pipe("gone");
        let helper = HelperEnd::serve(&name, HelperCalls::default()).unwrap();
        let (gone, hear_gone) = mpsc::channel();
        let gone = Mutex::new(gone);
        let supervisor = supervise(
            HelperLaunch {
                files_exe: PathBuf::from("no-such-files.exe"),
                pipe: name.clone(),
            },
            SupervisorCalls {
                on_gone: Arc::new(move || {
                    let _ = lock(&gone).send(());
                }),
                ..SupervisorCalls::default()
            },
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        while !supervisor.is_connected() {
            assert!(Instant::now() < deadline, "main never connected");
            thread::sleep(Duration::from_millis(10));
        }
        helper.disconnect();
        hear_gone
            .recv_timeout(Duration::from_secs(5))
            .expect("main hears the helper went");
        supervisor.stop(false);
    }

    #[test]
    fn win_e_goes_to_the_tray_and_its_presses_reach_main() {
        let name = pipe("win-e");
        let (hold_heard, hear_hold) = mpsc::channel();
        let hold_heard = Mutex::new(hold_heard);
        let helper = HelperEnd::serve(
            &name,
            HelperCalls {
                on_hold: Arc::new(move |hold| lock(&hold_heard).send(hold).unwrap()),
                ..HelperCalls::default()
            },
        )
        .unwrap();
        let (tray_heard, hear_tray) = mpsc::channel();
        let (held_heard, hear_held) = mpsc::channel();
        let main = MainEnd::connect(
            &name,
            MainCalls {
                on_tray: Box::new(move |item| tray_heard.send(item).unwrap()),
                on_held: Box::new(move |held| held_heard.send(held).unwrap()),
                ..MainCalls::default()
            },
        )
        .unwrap();
        let wait = Duration::from_secs(5);
        main.hold_win_e(true).unwrap();
        assert!(
            hear_hold.recv_timeout(wait).unwrap(),
            "the helper is asked to hold it"
        );
        send_when_connected(&helper, TrayItem::WinE);
        assert_eq!(hear_tray.recv_timeout(wait).unwrap(), TrayItem::WinE);
        assert!(helper.send_held(true));
        assert!(
            hear_held.recv_timeout(wait).unwrap(),
            "main hears it's held"
        );
    }
}
