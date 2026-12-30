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
use crate::{CaptureDone, CaptureKey, CaptureKind, Conflict};
use crate::{CaptureEvent, CaptureRequest, CaptureSettings, KeysReport, RecordingState};

/// CREATE_NO_WINDOW: the helper has no window, and never a console.
const NO_WINDOW: u32 = 0x0800_0000;
/// How long main waits for a helper it started to answer.
const STARTS_WITHIN: Duration = Duration::from_secs(5);

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A tray choice, as the helper sends it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayItem {
    /// "Show Files", or a click on the icon.
    Show,
    NewWindow,
    /// "Exit Files": main quits, then tells the helper to exit.
    Exit,
    /// Win+E, held by the tray (`wine.pressed`).
    WinE,
}

impl TrayItem {
    fn name(self) -> &'static str {
        match self {
            TrayItem::Show => "show",
            TrayItem::NewWindow => "new-window",
            TrayItem::Exit => "exit",
            TrayItem::WinE => "win-e",
        }
    }

    fn named(name: &str) -> Option<TrayItem> {
        [TrayItem::Show, TrayItem::NewWindow, TrayItem::Exit]
            .into_iter()
            .find(|item| item.name() == name)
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
    /// Main asks for a capture (a palette command).
    pub on_capture: Arc<dyn Fn(CaptureRequest) + Send + Sync>,
    /// Main asks the running recording to stop, keeping it ("Stop it and exit").
    pub on_stop_recording: Arc<dyn Fn() + Send + Sync>,
}

impl Default for HelperCalls {
    fn default() -> Self {
        Self {
            on_exit: Arc::new(|| {}),
            on_hold: Arc::new(|_| {}),
            on_settings: Arc::new(|_| {}),
            on_capture: Arc::new(|_| {}),
            on_stop_recording: Arc::new(|| {}),
        }
    }
}

/// The helper's end: answers main's pings, and passes tray choices to the main connected
/// now.
#[derive(Clone, Default)]
pub struct HelperEnd {
    /// The main connected now, and its process.
    main: Arc<Mutex<Option<(Peer, u32)>>>,
}

impl HelperEnd {
    /// Serves main's connections to `pipe`, one at a time, on a thread of its own; `calls`
    /// say what each of main's messages does.
    pub fn serve(pipe: &str, calls: HelperCalls) -> io::Result<HelperEnd> {
        let mut listener = files_win::pipe_server(pipe)?;
        let end = HelperEnd::default();
        let (connected, pipe) = (Arc::clone(&end.main), pipe.to_owned());
        thread::spawn(move || {
            loop {
                if let Ok(client) = listener.accept() {
                    let main_pid = files_win::pipe_client_pid(&client).unwrap_or(0);
                    let (gone, hear_gone) = mpsc::channel();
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
                            "settings.push" => {
                                let captures = m.body.get("captures").cloned().unwrap_or_default();
                                if let Ok(settings) = serde_json::from_value(captures) {
                                    (calls.on_settings)(settings);
                                }
                            }
                            "capture.start" => {
                                if let Ok(request) = serde_json::from_value(m.body) {
                                    (calls.on_capture)(request);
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
                    *lock(&connected) = Some((peer, main_pid));
                    let _ = hear_gone.recv();
                    *lock(&connected) = None;
                }
                // One main at a time: the next listener once this one has gone.
                listener = files_ipc::listen_again(&pipe);
            }
        });
        Ok(end)
    }

    /// Passes `item` to main; false when no main is connected.
    pub fn send(&self, item: TrayItem) -> bool {
        let sent = match item {
            TrayItem::WinE => message(0, "wine.pressed", serde_json::Value::Null),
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

    /// Tells main which capture keys the helper holds (`capture.keys`).
    pub fn send_keys(&self, report: &KeysReport) -> bool {
        self.send_message(&message(0, "capture.keys", report.to_json()), false)
    }

    /// Tells main how a capture ended (`capture.done`, `capture.failed`).
    pub fn send_capture(&self, event: &CaptureEvent) -> bool {
        let sent = match event {
            CaptureEvent::Done(done) => message(
                0,
                "capture.done",
                serde_json::to_value(done).unwrap_or_default(),
            ),
            CaptureEvent::Failed(reason) => {
                message(0, "capture.failed", serde_json::json!({ "reason": reason }))
            }
        };
        self.send_message(&sent, false)
    }

    /// Tells main whether a recording runs, and is paused (`recording.state`).
    pub fn send_recording(&self, state: RecordingState) -> bool {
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
                    let item = m.body.get("action").and_then(serde_json::Value::as_str);
                    if let Some(item) = item.and_then(TrayItem::named) {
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

    /// Asks the helper for a capture.
    pub fn start_capture(&self, request: &CaptureRequest) -> io::Result<()> {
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
        let (tray, held, keys, captured, recording) = (
            Arc::clone(&calls.on_tray),
            Arc::clone(&calls.on_held),
            Arc::clone(&calls.on_keys),
            Arc::clone(&calls.on_capture),
            Arc::clone(&calls.on_recording),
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
                on_closed: Box::new(move || drop(lock(&closed.link).take())),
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
        while !helper.send(item) {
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
                on_capture: Arc::new(move |request| lock(&asked).send(request).unwrap()),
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
            note: None,
        });
        let deadline = Instant::now() + wait;
        while !helper.send_capture(&done) {
            assert!(Instant::now() < deadline, "main never counted as connected");
            thread::sleep(Duration::from_millis(10));
        }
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
        assert_eq!(hear_state.recv_timeout(wait).unwrap(), paused);
        main.stop_recording().unwrap();
        hear_stop
            .recv_timeout(wait)
            .expect("the helper hears the stop");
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
