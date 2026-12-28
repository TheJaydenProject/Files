//! The capture pipe (DESIGN §7.3): main pings and the helper answers; the helper sends the
//! tray's choices (`tray.action {action}`); main tells the helper when to exit.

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

/// The helper's end: answers main's pings, and passes tray choices to the main connected
/// now.
#[derive(Clone, Default)]
pub struct HelperEnd {
    /// The main connected now, and its process.
    main: Arc<Mutex<Option<(Peer, u32)>>>,
}

impl HelperEnd {
    /// Serves main's connections to `pipe`, one at a time, on a thread of its own;
    /// `on_exit` runs when main says to exit, `on_hold` when it says whether to hold Win+E.
    pub fn serve(
        pipe: &str,
        on_exit: impl Fn() + Send + Sync + 'static,
        on_hold: impl Fn(bool) + Send + Sync + 'static,
    ) -> io::Result<HelperEnd> {
        let mut listener = files_win::pipe_server(pipe)?;
        let end = HelperEnd::default();
        let (connected, pipe) = (Arc::clone(&end.main), pipe.to_owned());
        let (on_exit, on_hold) = (Arc::new(on_exit), Arc::new(on_hold));
        thread::spawn(move || {
            loop {
                if let Ok(client) = listener.accept() {
                    let main_pid = files_win::pipe_client_pid(&client).unwrap_or(0);
                    let (gone, hear_gone) = mpsc::channel();
                    let (on_exit, on_hold) = (Arc::clone(&on_exit), Arc::clone(&on_hold));
                    let peer = Peer::start(
                        client,
                        move |peer, m| match m.kind.as_str() {
                            "ping" => {
                                let _ = peer.send(&message(m.id, "pong", serde_json::Value::Null));
                            }
                            "exit" => on_exit(),
                            "hotkeys.win_e" => {
                                on_hold(
                                    m.body.get("hold").and_then(serde_json::Value::as_bool)
                                        == Some(true),
                                );
                            }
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
        self.send_message(&sent)
    }

    /// Tells main whether the tray holds Win+E now (`hotkeys.status`).
    pub fn send_held(&self, held: bool) -> bool {
        self.send_message(&message(
            0,
            "hotkeys.status",
            serde_json::json!({ "held": held }),
        ))
    }

    fn send_message(&self, sent: &Message) -> bool {
        lock(&self.main).as_ref().is_some_and(|(peer, main_pid)| {
            // A tray click or Win+E gave the helper the right to bring a window to the
            // front; main opens the window, so it gets the right too.
            if *main_pid != 0 {
                files_win::allow_set_foreground(*main_pid);
            }
            peer.send(sent).is_ok()
        })
    }
}

/// Main's end of the capture pipe.
#[derive(Clone)]
pub struct MainEnd {
    peer: Peer,
    helper_pid: u32,
}

impl MainEnd {
    /// Connects to the helper serving `pipe`: its pongs go to `on_pong`, its tray choices
    /// and Win+E presses to `on_tray`, whether it holds Win+E to `on_held`, and
    /// `on_closed` runs once it has gone.
    pub fn connect(
        pipe: &str,
        on_pong: impl Fn() + Send + 'static,
        on_tray: impl Fn(TrayItem) + Send + 'static,
        on_held: impl Fn(bool) + Send + 'static,
        on_closed: impl FnOnce() + Send + 'static,
    ) -> io::Result<MainEnd> {
        let client = files_win::pipe_client(pipe)?;
        // Only a helper running as this user: another account could take the name first.
        let helper_pid = files_ipc::same_user_server(&client)?;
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
                _ => {}
            },
            on_closed,
        );
        Ok(MainEnd { peer, helper_pid })
    }

    /// Asks the helper to hold Win+E, or to let it go.
    pub fn hold_win_e(&self, hold: bool) -> io::Result<()> {
        self.peer.send(&message(
            1,
            "hotkeys.win_e",
            serde_json::json!({ "hold": hold }),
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
}

type OnTray = Arc<dyn Fn(TrayItem) + Send + Sync>;
type OnHeld = Arc<dyn Fn(bool) + Send + Sync>;

/// Watches the helper on a thread of its own: connects, starting one when none runs;
/// pings every 10 s; after three missed pings ends it and starts another, then calls
/// `on_restart`. Tray choices and Win+E presses go to `on_tray`; whether the tray holds
/// Win+E to `on_held`.
pub fn supervise(
    launch: HelperLaunch,
    on_tray: impl Fn(TrayItem) + Send + Sync + 'static,
    on_held: impl Fn(bool) + Send + Sync + 'static,
    on_restart: impl Fn() + Send + Sync + 'static,
) -> Supervisor {
    let shared = Arc::new(Shared {
        link: Mutex::new(None),
        health: Mutex::new(Health::default()),
        stopped: AtomicBool::new(false),
        hold_win_e: AtomicBool::new(false),
    });
    let watching = Arc::clone(&shared);
    let (on_tray, on_held): (OnTray, OnHeld) = (Arc::new(on_tray), Arc::new(on_held));
    thread::spawn(move || {
        let mut next_beat = Instant::now() + PING_EVERY;
        while !watching.stopped.load(Ordering::SeqCst) {
            if lock(&watching.link).is_none() {
                match connect_or_start(&launch, &watching, &on_tray, &on_held) {
                    Some(end) => {
                        // Never a "let go" here: a helper may hold Win+E for an Explorer
                        // that ignores it; only restarting Explorer lets go.
                        if watching.hold_win_e.load(Ordering::SeqCst) {
                            let _ = end.hold_win_e(true);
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
                        on_restart();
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
    on_tray: &OnTray,
    on_held: &OnHeld,
) -> Option<MainEnd> {
    let connect = || {
        let (pongs, closed) = (Arc::clone(shared), Arc::clone(shared));
        let (tray, held) = (Arc::clone(on_tray), Arc::clone(on_held));
        MainEnd::connect(
            &launch.pipe,
            move || lock(&pongs.health).pong(),
            move |item| tray(item),
            move |is_held| held(is_held),
            move || drop(lock(&closed.link).take()),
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
        let helper = HelperEnd::serve(&name, || {}, |_| {}).unwrap();
        assert!(!helper.send(TrayItem::Show), "no main connected yet");
        let (tray_heard, hear_tray) = mpsc::channel();
        let (pong_heard, hear_pong) = mpsc::channel();
        let main = MainEnd::connect(
            &name,
            move || pong_heard.send(()).unwrap(),
            move |item| tray_heard.send(item).unwrap(),
            |_| {},
            || {},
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
        let _helper =
            HelperEnd::serve(&name, move || exit_heard.send(()).unwrap(), |_| {}).unwrap();
        let main = MainEnd::connect(&name, || {}, |_| {}, |_| {}, || {}).unwrap();
        main.tell_exit().unwrap();
        hear_exit
            .recv_timeout(Duration::from_secs(5))
            .expect("the helper hears exit");
    }

    #[test]
    fn win_e_goes_to_the_tray_and_its_presses_reach_main() {
        let name = pipe("win-e");
        let (hold_heard, hear_hold) = mpsc::channel();
        let helper =
            HelperEnd::serve(&name, || {}, move |hold| hold_heard.send(hold).unwrap()).unwrap();
        let (tray_heard, hear_tray) = mpsc::channel();
        let (held_heard, hear_held) = mpsc::channel();
        let main = MainEnd::connect(
            &name,
            || {},
            move |item| tray_heard.send(item).unwrap(),
            move |held| held_heard.send(held).unwrap(),
            || {},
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
