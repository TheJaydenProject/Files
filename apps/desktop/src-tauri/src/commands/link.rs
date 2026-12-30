//! Link in the app (DESIGN FR-17, 7.9): this PC's identity for Settings, Link, the PCs
//! allowed to see and drive it (state.toml), and server mode: the host started and
//! stopped as `link.serve` and `link.relay` say, its consent question asked in the window
//! in front, the "being viewed" banner and blanking while a session runs, and what the
//! tray shows of it all.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use files_capture::{LinkTray, RemotePc};
use files_core::{ErrorCode, IpcError};
use files_link::{
    Allowed, ConsentAnswer, ConsentRequest, Host, HostConfig, HostContext, HostEvent, HostSettings,
    Pace, Peer, PeerBook, Peers,
};
use files_net::ConnKind;
use files_settings::{Config, DataDir, EditError, LinkPeerState, State};
use serde::{Deserialize, Serialize};
use tauri::Manager;
use tauri_specta::Event;
use tokio::sync::{oneshot, watch};

use crate::AppState;

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// This PC's name as Windows gives it, which the viewer's window shows.
fn computer_name() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "This PC".to_owned())
}

/// What server mode should be: listening on the LAN (every interface, port 47770) and
/// waiting at the relay when one is set; None while `link.serve` is off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Serve {
    pub lan: SocketAddr,
    pub relay: Option<String>,
}

pub fn serve_wanted(config: &Config) -> Option<Serve> {
    config.link.serve.then(|| Serve {
        lan: SocketAddr::from(([0, 0, 0, 0], files_link::LAN_PORT)),
        relay: (!config.link.relay.is_empty()).then(|| config.link.relay.clone()),
    })
}

/// The PCs allowed to see and drive this one, kept in state.toml and read fresh each
/// time, so a hand edit or Settings' Forget counts at once.
pub struct StatePeers(pub DataDir);

impl PeerBook for StatePeers {
    fn allows(&self, public_key: &[u8; 32]) -> bool {
        read_peers(&self.0).allows(public_key)
    }

    fn pin(&self, peer: Peer) {
        let mut peers = read_peers(&self.0);
        peers.pin(peer);
        if let Err(e) = files_settings::save_link_peers(&self.0, &peers_to_state(&peers)) {
            tracing::warn!(error = %e, "a PC allowed Always wasn't kept in state.toml");
        }
    }

    fn seen(&self, public_key: &[u8; 32]) {
        let mut peers = read_peers(&self.0);
        peers.seen(public_key, now_ms());
        if let Err(e) = files_settings::save_link_peers(&self.0, &peers_to_state(&peers)) {
            tracing::warn!(error = %e, "a PC's last visit wasn't kept in state.toml");
        }
    }
}

/// A consent question as the window shows it.
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ConsentQuestionDto {
    #[specta(type = u32)]
    pub id: u64,
    pub name: String,
    pub fingerprint: String,
}

/// The consent questions waiting for the person at this PC, oldest first.
#[derive(Default)]
pub struct Questions {
    next: AtomicU64,
    waiting: Mutex<BTreeMap<u64, (ConsentRequest, oneshot::Sender<ConsentAnswer>)>>,
}

impl Questions {
    /// Puts a question; its answer comes on the receiver.
    pub fn ask(&self, request: ConsentRequest) -> (u64, oneshot::Receiver<ConsentAnswer>) {
        let id = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        let (answer, answered) = oneshot::channel();
        lock(&self.waiting).insert(id, (request, answer));
        (id, answered)
    }

    /// The questions still waiting (one the other PC stopped waiting for goes).
    pub fn pending(&self) -> Vec<ConsentQuestionDto> {
        let mut waiting = lock(&self.waiting);
        waiting.retain(|_, (_, answer)| !answer.is_closed());
        waiting
            .iter()
            .map(|(id, (request, _))| ConsentQuestionDto {
                id: *id,
                name: request.name.clone(),
                fingerprint: request.fingerprint.clone(),
            })
            .collect()
    }

    /// Answers question `id`.
    pub fn answer(&self, id: u64, answer: ConsentAnswer) -> Result<(), IpcError> {
        let gone = || {
            IpcError::new(
                ErrorCode::NotFound,
                "This question has gone: the other PC stopped waiting.",
            )
        };
        let (_, waiting) = lock(&self.waiting).remove(&id).ok_or_else(gone)?;
        waiting.send(answer).map_err(|_| gone())
    }
}

/// Who views this PC now, and the banner that says so.
struct Viewed {
    session: u64,
    name: String,
    _banner: Option<files_win::ViewedBar>,
}

/// This PC blanked while a session runs (DESIGN 7.9): the black windows, and the hooks
/// that ignore its own keyboard and mouse when Settings asks for that too.
struct Blanked {
    _screens: files_win::BlankScreens,
    input: Option<files_win::InputBlock>,
}

/// Link's state in main.
pub struct LinkService {
    pub questions: Arc<Questions>,
    settings: watch::Sender<HostSettings>,
    desired: watch::Sender<Option<Serve>>,
    host: Arc<Mutex<Option<Host>>>,
    problem: Arc<Mutex<Option<String>>>,
    viewed: Arc<Mutex<Option<Viewed>>>,
    blanked: Arc<Mutex<Option<Blanked>>>,
    /// This PC's id once link.key is read: "Online at the relay" leaves it out.
    own_id: Arc<Mutex<String>>,
    /// The Link windows open, each viewing another PC.
    windows: ViewerWindows,
}

impl Default for LinkService {
    fn default() -> Self {
        LinkService {
            questions: Arc::default(),
            settings: watch::Sender::new(HostSettings {
                name: computer_name(),
                take_over: false,
                blank: false,
            }),
            desired: watch::Sender::new(None),
            host: Arc::default(),
            problem: Arc::default(),
            viewed: Arc::default(),
            blanked: Arc::default(),
            own_id: Arc::default(),
            windows: ViewerWindows::default(),
        }
    }
}

/// A consent question is waiting: the window in front shows it (`link_consent_pending`).
#[derive(Debug, Clone, Serialize, specta::Type, tauri_specta::Event)]
pub struct LinkConsentAsked;

/// Server mode, the relay or who views this PC changed: Settings reads `link_status`.
#[derive(Debug, Clone, Serialize, specta::Type, tauri_specta::Event)]
pub struct LinkChanged;

/// The windows and the tray hear that Link changed.
fn tell_windows(app: &tauri::AppHandle) {
    push_tray(&app.state::<AppState>());
    if let Err(e) = LinkChanged.emit(app) {
        tracing::warn!(error = %e, "the windows weren't told Link changed");
    }
}

/// What the tray shows of Link (`settings.push {link}`).
pub fn tray_state(
    config: &Config,
    viewer: Option<String>,
    online: &[String],
    own_id: &str,
) -> LinkTray {
    let (connections, _) = crate::commands::net::connections_of(&config.connections);
    LinkTray {
        serve: config.link.serve,
        viewer,
        remotes: connections
            .into_iter()
            .filter(|c| c.kind == ConnKind::Link)
            .map(|c| RemotePc {
                name: c.name,
                id: c.host,
            })
            .collect(),
        online: online.iter().filter(|id| *id != own_id).cloned().collect(),
        blank: config.blank.while_viewing,
        awake_hours: config.awake.hours,
        awake_with_server: config.awake.with_server,
    }
}

/// Tells the helper what its tray shows of Link now; a helper started later hears it too.
pub fn push_tray(state: &AppState) {
    let viewer = lock(&state.link.viewed).as_ref().map(|v| v.name.clone());
    let online = lock(&state.link.host)
        .as_ref()
        .map(Host::relay_online)
        .unwrap_or_default();
    let own_id = lock(&state.link.own_id).clone();
    let tray = tray_state(&state.settings.config(), viewer, &online, &own_id);
    if let Some(helper) = lock(&state.helper).as_ref() {
        helper.push_link(tray);
    }
}

/// `[blank]` as sessions carry it out on this Windows.
fn blank_plan_of(config: &Config) -> files_link::BlankPlan {
    files_link::blank_plan(
        config.blank.while_viewing,
        config.blank.ignore_input,
        files_win::can_blank(),
    )
}

/// Blanks this PC, and ignores its own keyboard and mouse, while a session runs and the
/// settings say so; lets go otherwise. Someone views this PC only in a real session
/// (`on_host_event`), so no test shows a blanking window or installs the hooks.
fn sync_blank(state: &AppState) {
    let plan = blank_plan_of(&state.settings.config());
    let is_viewed = lock(&state.link.viewed).is_some();
    let mut blanked = lock(&state.link.blanked);
    if !(is_viewed && plan.blank) {
        *blanked = None;
        return;
    }
    if blanked.is_none() {
        match files_win::BlankScreens::show() {
            Ok(screens) => {
                *blanked = Some(Blanked {
                    _screens: screens,
                    input: None,
                });
            }
            Err(e) => {
                tracing::warn!(error = %e, "this PC's screens weren't blanked");
                return;
            }
        }
    }
    if let Some(now) = blanked.as_mut() {
        if !plan.ignore_input {
            now.input = None;
        } else if now.input.is_none() {
            now.input = files_win::InputBlock::install()
                .map_err(|e| tracing::warn!(error = %e, "this PC's own input isn't ignored"))
                .ok();
        }
    }
}

/// The host's settings and server mode as config.toml says now; the reconciler started
/// by `start` does the rest. Blanking and the tray follow at once.
pub fn apply_settings(state: &AppState) {
    let config = state.settings.config();
    let next = HostSettings {
        name: computer_name(),
        take_over: config.link.take_over,
        blank: blank_plan_of(&config).blank,
    };
    state.link.settings.send_if_modified(|now| {
        let changed = *now != next;
        *now = next.clone();
        changed
    });
    let wanted = serve_wanted(&config);
    state.link.desired.send_if_modified(|now| {
        let changed = *now != wanted;
        now.clone_from(&wanted);
        changed
    });
    sync_blank(state);
    push_tray(state);
}

/// Tells the windows and the tray of each change `changes` hears, until its host stops.
fn tell_of_changes<T: Send + Sync + 'static>(
    app: &tauri::AppHandle,
    changes: Option<watch::Receiver<T>>,
) {
    let Some(mut changes) = changes else {
        return;
    };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        while changes.changed().await.is_ok() {
            tell_windows(&app);
        }
    });
}

/// Keeps the host as server mode says, one change after another, for as long as Files
/// runs.
pub fn start(app: &tauri::AppHandle) {
    let mut desired = app.state::<AppState>().link.desired.subscribe();
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            let wanted = desired.borrow_and_update().clone();
            reconcile(&app, wanted).await;
            if desired.changed().await.is_err() {
                break;
            }
        }
    });
}

/// Stops the host that runs (its sessions say goodbye), then starts one as `wanted` says.
async fn reconcile(app: &tauri::AppHandle, wanted: Option<Serve>) {
    let state = app.state::<AppState>();
    let running = lock(&state.link.host).take();
    if let Some(host) = running {
        host.stop().await;
    }
    *lock(&state.link.problem) = None;
    if let Some(wanted) = wanted {
        let started = match files_link::Identity::load_or_create(&state.settings.dir().link_key()) {
            Ok(identity) => {
                *lock(&state.link.own_id) = identity.id();
                let config = HostConfig {
                    lan: Some(wanted.lan),
                    relay: wanted.relay.map(|relay| (relay, None)),
                };
                Host::start(Arc::new(identity), config, host_context(app, &state))
                    .await
                    .map_err(|e| {
                        format!(
                            "Server mode couldn't listen on port {}: {e}",
                            files_link::LAN_PORT
                        )
                    })
            }
            Err(e) => Err(format!("Server mode couldn't read link.key: {e}")),
        };
        match started {
            Ok(host) => {
                // Settings and the tray follow the relay as it changes.
                tell_of_changes(app, host.watch_relay());
                tell_of_changes(app, host.watch_online());
                *lock(&state.link.host) = Some(host);
            }
            Err(problem) => {
                tracing::warn!(%problem, "Link server mode didn't start");
                *lock(&state.link.problem) = Some(problem);
            }
        }
    }
    tell_windows(app);
}

/// What a host session needs from main.
fn host_context(app: &tauri::AppHandle, state: &AppState) -> HostContext {
    let (asking, hearing) = (app.clone(), app.clone());
    HostContext {
        peers: Arc::new(StatePeers(state.settings.dir().clone())),
        ask: Arc::new(move |request| ask_owner(&asking, request)),
        settings: state.link.settings.subscribe(),
        events: Arc::new(move |event| on_host_event(&hearing, event)),
        desk: Arc::new(files_link::WindowsDesk),
        pace: Pace::default(),
    }
}

/// Puts the consent question in a Files window brought to the front.
fn ask_owner(app: &tauri::AppHandle, request: ConsentRequest) -> oneshot::Receiver<ConsentAnswer> {
    let state = app.state::<AppState>();
    let (_, answer) = state.link.questions.ask(request);
    crate::window::show_files(app);
    if let Err(e) = LinkConsentAsked.emit(app) {
        tracing::warn!(error = %e, "the windows weren't told of a consent question");
    }
    answer
}

/// A session began or ended: the banner shows or goes, and the windows hear.
fn on_host_event(app: &tauri::AppHandle, event: HostEvent) {
    let state = app.state::<AppState>();
    match event {
        HostEvent::Started { session, name, .. } => {
            let host = Arc::clone(&state.link.host);
            let banner =
                files_win::ViewedBar::show(&format!("{name} is viewing this PC"), move || {
                    if let Some(host) = lock(&host).as_ref() {
                        host.disconnect();
                    }
                });
            if let Err(e) = &banner {
                tracing::warn!(error = %e, "the being-viewed banner didn't show");
            }
            *lock(&state.link.viewed) = Some(Viewed {
                session,
                name,
                _banner: banner.ok(),
            });
            sync_blank(&state);
            tell_windows(app);
        }
        HostEvent::Ended { session, reason } => {
            tracing::info!(%reason, "a Link session ended");
            let mut viewed = lock(&state.link.viewed);
            if viewed.as_ref().is_some_and(|v| v.session == session) {
                *viewed = None;
            }
            drop(viewed);
            sync_blank(&state);
            tell_windows(app);
        }
        HostEvent::Stats { .. } => {}
    }
}

/// Server mode as Settings, Link shows it.
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LinkStatusDto {
    /// Listening now.
    pub serving: bool,
    /// Why server mode isn't running although it is on.
    pub problem: Option<String>,
    /// This PC's name, which another PC on the LAN can open.
    pub name: String,
    pub port: u16,
    /// Where this PC stands with the relay, in words; None without one.
    pub relay: Option<String>,
    /// The other PCs waiting at the relay.
    pub online: Vec<String>,
    /// The PC viewing this one now.
    pub viewed_by: Option<String>,
}

#[tauri::command(async)]
pub fn link_status(state: tauri::State<'_, AppState>) -> LinkStatusDto {
    let host = lock(&state.link.host);
    LinkStatusDto {
        serving: host.is_some(),
        problem: lock(&state.link.problem).clone(),
        name: computer_name(),
        port: files_link::LAN_PORT,
        relay: host
            .as_ref()
            .and_then(Host::relay_status)
            .map(|status| status.words()),
        online: host.as_ref().map(Host::relay_online).unwrap_or_default(),
        viewed_by: lock(&state.link.viewed).as_ref().map(|v| v.name.clone()),
    }
}

/// The consent questions waiting, for a window that shows them.
#[tauri::command(async)]
pub fn link_consent_pending(state: tauri::State<'_, AppState>) -> Vec<ConsentQuestionDto> {
    state.link.questions.pending()
}

/// The consent question's three answers (DESIGN 7.9).
#[derive(Debug, Clone, Copy, Deserialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum ConsentChoice {
    Once,
    Always,
    Deny,
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
pub struct LinkConsentAnswerRequest {
    #[specta(type = u32)]
    pub id: u64,
    pub answer: ConsentChoice,
}

#[tauri::command(async)]
pub fn link_consent_answer(
    state: tauri::State<'_, AppState>,
    request: LinkConsentAnswerRequest,
) -> Result<(), IpcError> {
    let answer = match request.answer {
        ConsentChoice::Once => ConsentAnswer::Once,
        ConsentChoice::Always => ConsentAnswer::Always,
        ConsentChoice::Deny => ConsentAnswer::Deny,
    };
    state.link.questions.answer(request.id, answer)
}

/// Ends the sessions running now ("Disconnect"); server mode stays on.
#[tauri::command(async)]
pub fn link_disconnect(state: tauri::State<'_, AppState>) {
    disconnect(&state);
}

/// What a Link window hears on its channel.
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum LinkEvent {
    Connecting {
        target: String,
    },
    /// The host said hello; `checked` when its key gave the id dialled.
    Connected {
        name: String,
        fingerprint: String,
        width: u32,
        height: u32,
        checked: bool,
    },
    /// One access unit, in base64, at `ts` microseconds. (Typed as the number it is in
    /// JavaScript, which holds it whole; f64 would let it be null.)
    Video {
        #[specta(type = u32)]
        ts: u64,
        keyframe: bool,
        au: String,
    },
    Notice {
        text: String,
    },
    /// The host's numbers for the delay details.
    Stats {
        #[serde(rename = "rttMs")]
        rtt_ms: u32,
        fps: u32,
        kbps: u32,
        #[serde(rename = "encodeMs")]
        encode_ms: f32,
    },
    Blank {
        on: bool,
    },
    /// The session is over, and why.
    Ended {
        reason: String,
    },
}

pub fn link_event(event: files_link::ViewerEvent) -> LinkEvent {
    use base64::Engine as _;
    match event {
        files_link::ViewerEvent::Connected {
            name,
            fingerprint,
            screen,
            checked,
        } => LinkEvent::Connected {
            name,
            fingerprint,
            width: screen.map_or(0, |s| s.width),
            height: screen.map_or(0, |s| s.height),
            checked,
        },
        files_link::ViewerEvent::Video { ts, keyframe, au } => LinkEvent::Video {
            ts,
            keyframe,
            au: base64::engine::general_purpose::STANDARD.encode(au),
        },
        files_link::ViewerEvent::Notice { text } => LinkEvent::Notice { text },
        files_link::ViewerEvent::Stats(stats) => LinkEvent::Stats {
            rtt_ms: stats.rtt_ms,
            fps: stats.fps,
            kbps: stats.kbps,
            encode_ms: stats.encode_ms,
        },
        files_link::ViewerEvent::Blank { on } => LinkEvent::Blank { on },
    }
}

/// A mouse button the window sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum ButtonDto {
    Left,
    Middle,
    Right,
    Back,
    Forward,
}

/// The window's keyboard and mouse (DESIGN 7.9: scan codes, 0 to 65535 coordinates).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum InputEventDto {
    Key {
        scan: u16,
        extended: bool,
        down: bool,
    },
    Mouse {
        x: u16,
        y: u16,
        button: Option<ButtonDto>,
        down: bool,
    },
    Wheel {
        delta: i32,
        horizontal: bool,
    },
}

pub fn input_of(event: InputEventDto) -> files_link::InputEvent {
    use files_link::{InputEvent, MouseButton};
    match event {
        InputEventDto::Key {
            scan,
            extended,
            down,
        } => InputEvent::Key {
            scan,
            extended,
            down,
        },
        InputEventDto::Mouse { x, y, button, down } => InputEvent::Mouse {
            x,
            y,
            button: button.map(|b| match b {
                ButtonDto::Left => MouseButton::Left,
                ButtonDto::Middle => MouseButton::Middle,
                ButtonDto::Right => MouseButton::Right,
                ButtonDto::Back => MouseButton::Back,
                ButtonDto::Forward => MouseButton::Forward,
            }),
            down,
        },
        InputEventDto::Wheel { delta, horizontal } => InputEvent::Wheel { delta, horizontal },
    }
}

/// `target` as the Id box takes it, or why not, before any window opens.
pub fn checked_target(target: &str) -> Result<files_link::Target, IpcError> {
    files_link::parse_target(target).map_err(|e| IpcError::new(ErrorCode::Invalid, e.to_string()))
}

/// A Link window: the PC it opens, and where its keyboard and mouse go once connected.
struct ViewerSlot {
    target: String,
    commands: Option<tokio::sync::mpsc::Sender<files_link::ViewerCommand>>,
}

/// The Link windows open now, by label.
#[derive(Default)]
pub struct ViewerWindows {
    next: AtomicU64,
    slots: Mutex<std::collections::HashMap<String, ViewerSlot>>,
}

impl ViewerWindows {
    fn command(&self, label: &str, command: files_link::ViewerCommand) {
        let sender = lock(&self.slots)
            .get(label)
            .and_then(|slot| slot.commands.clone());
        if let Some(sender) = sender {
            // A full queue drops the event: the session is far behind anyway.
            let _ = sender.try_send(command);
        }
    }
}

/// Opens a Link window for `target` (an id, id@address or an address).
pub fn open_link_window(app: &tauri::AppHandle, target: &str) -> Result<(), IpcError> {
    let target = target.trim();
    let is_demo = cfg!(debug_assertions) && target == demo::TARGET;
    if !is_demo {
        checked_target(target)?;
    }
    let state = app.state::<AppState>();
    let label = format!(
        "link-{}",
        state.link.windows.next.fetch_add(1, Ordering::SeqCst) + 1
    );
    lock(&state.link.windows.slots).insert(
        label.clone(),
        ViewerSlot {
            target: target.to_owned(),
            commands: None,
        },
    );
    let look = state.settings.config().look.clone();
    crate::window::build_window(
        app,
        &label,
        &look,
        crate::window::cascaded_place(app).as_ref(),
    )
    .map_err(|e| {
        lock(&state.link.windows.slots).remove(&label);
        IpcError::new(
            ErrorCode::Internal,
            format!("The Link window didn't open: {e}"),
        )
    })
}

/// A Link window closed: its session ends (the viewer says goodbye).
pub fn forget_window(app: &tauri::AppHandle, label: &str) {
    lock(&app.state::<AppState>().link.windows.slots).remove(label);
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
pub struct LinkOpenRequest {
    pub target: String,
}

/// Opens a Link window for the PC the Connect dialog names.
#[tauri::command(async)]
pub fn link_open(app: tauri::AppHandle, request: LinkOpenRequest) -> Result<(), IpcError> {
    open_link_window(&app, &request.target)
}

/// The PC this Link window opens, as typed.
#[tauri::command(async)]
pub fn link_target(window: tauri::Window, state: tauri::State<'_, AppState>) -> Option<String> {
    lock(&state.link.windows.slots)
        .get(window.label())
        .map(|slot| slot.target.clone())
}

/// Connects this Link window to its PC; everything it hears comes on `channel`.
#[tauri::command(async)]
pub fn link_connect(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    channel: tauri::ipc::Channel<LinkEvent>,
) -> Result<(), IpcError> {
    let label = window.label().to_owned();
    let (commands_tx, commands) = tokio::sync::mpsc::channel(256);
    let target_text = {
        let mut slots = lock(&state.link.windows.slots);
        let slot = slots
            .get_mut(&label)
            .ok_or_else(|| IpcError::new(ErrorCode::NotFound, "This window has no PC to open."))?;
        slot.commands = Some(commands_tx);
        slot.target.clone()
    };
    let identity = files_link::Identity::load_or_create(&state.settings.dir().link_key())?;
    let relay = Some(state.settings.config().link.relay.clone()).filter(|r| !r.is_empty());
    let name = computer_name();
    let _ = channel.send(LinkEvent::Connecting {
        target: target_text.clone(),
    });
    let events = channel.clone();
    let on_event = move |event| {
        let _ = events.send(link_event(event));
    };
    if cfg!(debug_assertions) && target_text == demo::TARGET {
        let app = window.app_handle().clone();
        let ask: files_link::AskConsent = Arc::new(move |request| ask_owner(&app, request));
        tauri::async_runtime::spawn(async move {
            let reason = demo::run(identity, name, on_event, commands, ask).await;
            let _ = channel.send(LinkEvent::Ended { reason });
        });
        return Ok(());
    }
    let target = checked_target(&target_text)?;
    tauri::async_runtime::spawn(async move {
        let relay = relay.as_deref().map(|url| (url, None));
        let reason = match files_link::dial_target(&target, &identity, relay.clone()).await {
            Err(e) => e.to_string(),
            Ok(frames) => {
                let ended = files_link::run_viewer(
                    frames,
                    &identity,
                    &name,
                    target.expected_id(),
                    on_event,
                    commands,
                )
                .await;
                files_link::explain_end(ended, &target, relay).await
            }
        };
        let _ = channel.send(LinkEvent::Ended { reason });
    });
    Ok(())
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
pub struct LinkInputRequest {
    pub events: Vec<InputEventDto>,
}

/// The window's keyboard and mouse, in order, for the remote PC.
#[tauri::command(async)]
pub fn link_input(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: LinkInputRequest,
) {
    let events = request.events.into_iter().map(input_of).collect();
    state
        .link
        .windows
        .command(window.label(), files_link::ViewerCommand::Input(events));
}

/// Puts this PC's clipboard text on the remote PC's clipboard (it takes it while it lets
/// the viewer drive), for the window's Ctrl+V that follows.
#[tauri::command(async)]
pub fn link_paste(window: tauri::Window, state: tauri::State<'_, AppState>) {
    let text = files_win::clipboard_get(files_win::ClipFormat::Text)
        .ok()
        .flatten()
        .map(|bytes| crate::commands::editor::clip_to_text(&bytes));
    if let Some(text) = text.filter(|t| !t.is_empty()) {
        state
            .link
            .windows
            .command(window.label(), files_link::ViewerCommand::Clipboard(text));
    }
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LinkDecodedRequest {
    pub decode_ms: f32,
    pub fps: u32,
}

/// The window's decoder numbers, which answer the host's stats.
#[tauri::command(async)]
pub fn link_decoded(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: LinkDecodedRequest,
) {
    state.link.windows.command(
        window.label(),
        files_link::ViewerCommand::Decoded {
            decode_ms: request.decode_ms,
            fps: request.fps,
        },
    );
}

/// A Link window opened with the target "demo" in a debug build streams a synthetic
/// picture from a host in this very process: the whole viewer path (Noise, the codec,
/// the window's decoder) runs with no network, no screen captured and no input sent
/// anywhere, so an in-app check can see it work. Its host asks the person here first, as
/// a real host asks about a stranger, so the consent question shows with this fake PC.
/// Release builds have no such target.
mod demo {
    use std::io;
    use std::sync::Arc;

    use files_link::{
        AskConsent, EncodedUnit, Frames, HostContext, HostDesk, HostSettings, Identity, InputEvent,
        InputSink, Pace, Peer, PeerBook, Screen, ScreenSource, Sessions,
    };
    use tokio::sync::{mpsc, watch};

    pub const TARGET: &str = "demo";
    const SIZE: (u32, u32) = (640, 360);

    /// Knows no PC, so the demo viewer is asked about; Always pins nothing (state.toml
    /// stays as it is).
    struct KnowsNobody;
    impl PeerBook for KnowsNobody {
        fn allows(&self, _: &[u8; 32]) -> bool {
            false
        }
        fn pin(&self, _: Peer) {}
        fn seen(&self, _: &[u8; 32]) {}
    }

    /// Input that goes nowhere.
    struct Nowhere;
    impl InputSink for Nowhere {
        fn apply(&mut self, _: &InputEvent) -> io::Result<()> {
            Ok(())
        }
    }

    /// A moving pattern, encoded as a real host encodes its screen.
    struct Pattern {
        encoder: files_win::H264Encoder,
        frame: u32,
    }

    impl ScreenSource for Pattern {
        fn screen(&self) -> Screen {
            Screen {
                width: SIZE.0,
                height: SIZE.1,
            }
        }

        fn next_unit(&mut self, keyframe: bool) -> io::Result<Option<EncodedUnit>> {
            let (w, h) = (SIZE.0 as usize, SIZE.1 as usize);
            let n = self.frame as usize;
            let mut bgra = vec![0u8; w * h * 4];
            for y in 0..h {
                for x in 0..w {
                    let at = (y * w + x) * 4;
                    let band = ((x + n * 4) / 40).is_multiple_of(2);
                    bgra[at] = if band { 200 } else { 40 };
                    bgra[at + 1] = ((y * 255) / h) as u8;
                    bgra[at + 2] = ((x * 255) / w) as u8;
                    bgra[at + 3] = 255;
                }
            }
            let nv12 = files_link::bgra_to_nv12(SIZE.0, SIZE.1, &bgra);
            let at = i64::from(self.frame) * 333_333;
            let au = self
                .encoder
                .encode(&nv12, at, keyframe || self.frame == 0)?
                .concat();
            self.frame += 1;
            Ok((!au.is_empty()).then(|| EncodedUnit {
                keyframe: files_link::nal_kinds(&au).contains(&5),
                au,
                ts_us: u64::from(self.frame) * 33_333,
                encode_ms: 1.0,
            }))
        }

        fn set_bitrate(&mut self, bps: u32) {
            let _ = self.encoder.set_bitrate(bps);
        }
    }

    struct PatternDesk;
    impl HostDesk for PatternDesk {
        fn open(&self) -> io::Result<(Box<dyn ScreenSource>, Box<dyn InputSink>)> {
            let encoder = files_win::H264Encoder::new(SIZE.0, SIZE.1, 30, 2_000_000)?;
            Ok((Box::new(Pattern { encoder, frame: 0 }), Box::new(Nowhere)))
        }
        fn set_clipboard(&self, _: &str) -> io::Result<()> {
            Ok(())
        }
    }

    /// The demo session: a host in this process, joined to the viewer in memory, whose
    /// question goes to `ask`.
    pub async fn run(
        me: Identity,
        name: String,
        on_event: impl Fn(files_link::ViewerEvent) + Send,
        commands: mpsc::Receiver<files_link::ViewerCommand>,
        ask: AskConsent,
    ) -> String {
        let (near, far) = Frames::memory_pair();
        let host = match Identity::generate() {
            Ok(host) => Arc::new(host),
            Err(e) => return e.to_string(),
        };
        let (_settings, settings) = watch::channel(HostSettings {
            name: "Files demo".into(),
            take_over: true,
            blank: false,
        });
        let context = HostContext {
            peers: Arc::new(KnowsNobody),
            ask,
            settings,
            events: Arc::new(|_| {}),
            desk: Arc::new(PatternDesk),
            pace: Pace::default(),
        };
        tokio::spawn(files_link::serve_session(
            far,
            host,
            context,
            1,
            Sessions::default(),
        ));
        files_link::run_viewer(near, &me, &name, None, on_event, commands).await
    }
}

pub fn disconnect(state: &AppState) {
    if let Some(host) = lock(&state.link.host).as_ref() {
        host.disconnect();
    }
}

/// This PC's Link identity, as Settings, Link shows it.
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LinkIdentityDto {
    /// 32 base32 characters (DESIGN 7.9).
    pub fingerprint: String,
    /// What another PC types in the Id box.
    pub id: String,
    /// Where link.key is.
    pub key_path: String,
}

/// This PC's identity; link.key is made the first time it is asked for.
#[tauri::command(async)]
pub fn link_identity(state: tauri::State<'_, AppState>) -> Result<LinkIdentityDto, IpcError> {
    let path = state.settings.dir().link_key();
    let identity = files_link::Identity::load_or_create(&path)?;
    Ok(LinkIdentityDto {
        fingerprint: identity.fingerprint(),
        id: identity.id(),
        key_path: path.display().to_string(),
    })
}

/// A PC allowed to see and drive this one, as Settings, Link lists it.
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LinkPeerDto {
    pub id: String,
    pub name: String,
    pub fingerprint: String,
    /// Never asked again; else asked each time.
    pub always: bool,
    /// When it last connected, in ms since 1970.
    #[specta(type = Option<u32>)]
    pub last_seen_ms: Option<i64>,
}

/// One PC, by its id.
#[derive(Debug, Clone, Deserialize, specta::Type)]
pub struct LinkPeerRequest {
    pub id: String,
}

/// `peers` as Settings, Link lists them.
pub fn peer_rows(peers: &Peers) -> Vec<LinkPeerDto> {
    peers
        .list()
        .iter()
        .map(|peer| LinkPeerDto {
            id: peer.id.clone(),
            name: peer.name.clone(),
            fingerprint: peer.fingerprint(),
            always: peer.allowed == Allowed::Always,
            last_seen_ms: peer.last_seen_ms,
        })
        .collect()
}

/// The PCs state.toml lists now (read fresh, so a hand edit counts).
pub fn read_peers(dir: &DataDir) -> Peers {
    peers_from_state(&State::load(dir).0.link.peer)
}

/// Forgets the PC with `id` in state.toml; false when it wasn't there. It is asked again
/// the next time it wants to see and drive this PC.
pub fn forget_peer(dir: &DataDir, id: &str) -> Result<bool, EditError> {
    let mut peers = read_peers(dir);
    if !peers.forget(id) {
        return Ok(false);
    }
    files_settings::save_link_peers(dir, &peers_to_state(&peers))?;
    Ok(true)
}

/// The PCs allowed to see and drive this one.
#[tauri::command(async)]
pub fn link_peers(state: tauri::State<'_, AppState>) -> Vec<LinkPeerDto> {
    peer_rows(&read_peers(state.settings.dir()))
}

/// Forgets a PC: it is asked again next time. The list as it is now comes back.
#[tauri::command(async)]
pub fn link_peer_forget(
    state: tauri::State<'_, AppState>,
    request: LinkPeerRequest,
) -> Result<Vec<LinkPeerDto>, IpcError> {
    let dir = state.settings.dir();
    forget_peer(dir, &request.id).map_err(crate::commands::settings::to_ipc_error)?;
    Ok(peer_rows(&read_peers(dir)))
}

/// The PCs state.toml's `[[link.peer]]` lists. An entry whose key is no 32-byte key, or
/// whose `allowed` Files doesn't know, is left out; its id and fingerprint come from its
/// key, whatever the file says.
pub fn peers_from_state(entries: &[LinkPeerState]) -> Peers {
    Peers::new(
        entries
            .iter()
            .filter_map(|entry| {
                let public_key = files_link::decode_public_key(&entry.pubkey)?;
                let allowed = Allowed::named(&entry.allowed)?;
                let last_seen_ms = entry
                    .last_seen
                    .as_ref()
                    .and_then(files_settings::unix_ms_of);
                Some(Peer::new(public_key, &entry.name, allowed, last_seen_ms))
            })
            .collect(),
    )
}

/// `peers` as state.toml's `[[link.peer]]` writes them (DESIGN 8.3).
pub fn peers_to_state(peers: &Peers) -> Vec<LinkPeerState> {
    peers
        .list()
        .iter()
        .map(|peer| LinkPeerState {
            id: peer.id.clone(),
            name: peer.name.clone(),
            pubkey: files_link::encode_public_key(&peer.public_key),
            fingerprint: peer.fingerprint(),
            allowed: peer.allowed.name().to_owned(),
            last_seen: peer.last_seen_ms.map(files_settings::datetime_from_unix_ms),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use files_settings::ConnectionConfig;

    use super::*;

    #[test]
    fn the_tray_hears_link_as_the_settings_and_the_session_have_it() {
        let connection = |id: &str, kind: &str, name: &str, host: &str| ConnectionConfig {
            id: id.into(),
            kind: kind.into(),
            name: name.into(),
            host: host.into(),
            ..ConnectionConfig::default()
        };
        let mut config = Config::default();
        config.link.serve = true;
        config.blank.while_viewing = true;
        config.awake.hours = 5;
        config.awake.with_server = true;
        config.connections = vec![
            connection("c1", "link", "Study", "abcd2345efgh6789"),
            connection("c2", "ssh", "Build server", "build.example.com"),
        ];
        let online = [
            "abcd2345efgh6789".to_owned(),
            "mine2345efgh6789".to_owned(),
            "zzzz2345efgh6789".to_owned(),
        ];
        let tray = tray_state(&config, Some("laptop".into()), &online, "mine2345efgh6789");
        assert_eq!(
            tray,
            files_capture::LinkTray {
                serve: true,
                viewer: Some("laptop".into()),
                // Link PCs only.
                remotes: vec![files_capture::RemotePc {
                    name: "Study".into(),
                    id: "abcd2345efgh6789".into(),
                }],
                // This PC waits at the relay too, but isn't one to connect to.
                online: vec!["abcd2345efgh6789".into(), "zzzz2345efgh6789".into()],
                blank: true,
                awake_hours: 5,
                awake_with_server: true,
            }
        );
    }

    #[test]
    fn peers_go_to_state_toml_and_back_and_damaged_entries_are_left_out() {
        let office = files_link::Identity::from_seed([3; 32]);
        let mut peers = Peers::default();
        peers.pin(Peer::new(
            office.public_key(),
            "office-pc",
            Allowed::Always,
            Some(1_766_426_400_000),
        ));
        let written = peers_to_state(&peers);
        assert_eq!(written.len(), 1);
        assert_eq!(written[0].id, office.id());
        assert_eq!(written[0].fingerprint, office.fingerprint());
        assert_eq!(written[0].allowed, "always");
        assert_eq!(peers_from_state(&written), peers);
        let mut damaged = written.clone();
        damaged.push(LinkPeerState {
            pubkey: "not a key".into(),
            ..written[0].clone()
        });
        damaged.push(LinkPeerState {
            allowed: "sometimes".into(),
            ..written[0].clone()
        });
        // A hand-edited id or fingerprint doesn't name another PC: the key decides.
        damaged[0].id = "aaaaaaaaaaaaaaaa".into();
        damaged[0].fingerprint = "A".repeat(32);
        assert_eq!(peers_from_state(&damaged), peers);
    }

    #[test]
    fn forgetting_a_peer_takes_it_out_of_state_toml() {
        let d = tempfile::tempdir().unwrap();
        let dir = files_settings::DataDir::at(d.path());
        let office = files_link::Identity::from_seed([4; 32]);
        let laptop = files_link::Identity::from_seed([5; 32]);
        let mut peers = Peers::default();
        for (who, name) in [(&office, "office-pc"), (&laptop, "laptop")] {
            peers.pin(Peer::new(who.public_key(), name, Allowed::Always, None));
        }
        files_settings::save_link_peers(&dir, &peers_to_state(&peers)).unwrap();
        let listed = peer_rows(&read_peers(&dir));
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].name, "office-pc");
        assert_eq!(listed[0].fingerprint, office.fingerprint());
        assert!(listed[0].always);
        assert!(forget_peer(&dir, &office.id()).unwrap());
        let left = read_peers(&dir);
        assert!(!left.allows(&office.public_key()));
        assert!(left.allows(&laptop.public_key()));
        assert!(!forget_peer(&dir, &office.id()).unwrap(), "gone already");
    }

    #[test]
    fn server_mode_listens_on_the_lan_and_waits_at_the_relay_when_one_is_set() {
        let mut config = files_settings::Config::default();
        assert_eq!(serve_wanted(&config), None, "off by default (DESIGN 8.2)");
        config.link.serve = true;
        assert_eq!(
            serve_wanted(&config),
            Some(Serve {
                lan: "0.0.0.0:47770".parse().unwrap(),
                relay: None,
            })
        );
        config.link.relay = "wss://relay.example.net".into();
        assert_eq!(
            serve_wanted(&config).unwrap().relay.as_deref(),
            Some("wss://relay.example.net")
        );
    }

    #[test]
    fn the_peer_book_pins_into_state_toml() {
        use files_link::PeerBook;
        let d = tempfile::tempdir().unwrap();
        let dir = files_settings::DataDir::at(d.path());
        let book = StatePeers(dir.clone());
        let laptop = files_link::Identity::from_seed([6; 32]);
        assert!(!book.allows(&laptop.public_key()));
        book.pin(Peer::new(
            laptop.public_key(),
            "laptop",
            Allowed::Always,
            Some(1),
        ));
        assert!(book.allows(&laptop.public_key()));
        assert!(
            read_peers(&dir).allows(&laptop.public_key()),
            "it is in state.toml"
        );
        book.seen(&laptop.public_key());
        let seen = read_peers(&dir)
            .find(&laptop.public_key())
            .and_then(|p| p.last_seen_ms);
        assert!(seen.is_some_and(|ms| ms > 1_000), "{seen:?}");
    }

    fn request(name: &str) -> files_link::ConsentRequest {
        files_link::ConsentRequest {
            name: name.into(),
            fingerprint: "A".repeat(32),
            public_key: [7; 32],
        }
    }

    #[test]
    fn viewer_events_reach_the_window_as_link_events() {
        let video = link_event(files_link::ViewerEvent::Video {
            ts: 5_000_000_000,
            keyframe: true,
            au: vec![0, 0, 0, 1, 0x67],
        });
        let json = serde_json::to_value(&video).unwrap();
        assert_eq!(json["kind"], "video");
        assert_eq!(json["au"], "AAAAAWc=", "the access unit in base64");
        assert_eq!(json["ts"], 5_000_000_000_u64, "past 32 bits, still whole");
        let stats = link_event(files_link::ViewerEvent::Stats(files_link::Stats {
            rtt_ms: 12,
            fps: 30,
            kbps: 5_000,
            encode_ms: 4.5,
            decode_ms: 0.0,
        }));
        let json = serde_json::to_value(&stats).unwrap();
        assert_eq!(json["rttMs"], 12);
        assert_eq!(json["encodeMs"], 4.5);
        let connected = link_event(files_link::ViewerEvent::Connected {
            name: "office-pc".into(),
            fingerprint: "F".repeat(32),
            screen: Some(files_link::Screen {
                width: 1920,
                height: 1080,
            }),
            checked: true,
        });
        let json = serde_json::to_value(&connected).unwrap();
        assert_eq!(
            (json["width"].as_u64(), json["checked"].as_bool()),
            (Some(1920), Some(true))
        );
    }

    #[test]
    fn the_window_input_becomes_link_input() {
        assert_eq!(
            input_of(InputEventDto::Mouse {
                x: 10,
                y: 20,
                button: Some(ButtonDto::Back),
                down: true,
            }),
            files_link::InputEvent::Mouse {
                x: 10,
                y: 20,
                button: Some(files_link::MouseButton::Back),
                down: true,
            }
        );
        let json = r#"{"kind":"key","scan":30,"extended":false,"down":true}"#;
        let key: InputEventDto = serde_json::from_str(json).unwrap();
        assert_eq!(
            input_of(key),
            files_link::InputEvent::Key {
                scan: 30,
                extended: false,
                down: true,
            }
        );
    }

    #[test]
    fn a_target_that_is_neither_id_nor_address_is_refused_before_a_window_opens() {
        assert!(checked_target("abcdefghijklmnop").is_ok());
        assert!(checked_target("192.168.1.20").is_ok());
        let refused = checked_target("two words").unwrap_err();
        assert!(
            refused.message.contains("neither an id nor an address"),
            "{}",
            refused.message
        );
    }

    #[test]
    fn a_consent_answer_reaches_the_session_that_asked() {
        let questions = Questions::default();
        let (id, mut answer) = questions.ask(request("laptop"));
        let (other, _other_answer) = questions.ask(request("tablet"));
        assert_ne!(id, other);
        let pending = questions.pending();
        assert_eq!(pending.len(), 2);
        assert_eq!(pending[0].name, "laptop");
        questions
            .answer(id, files_link::ConsentAnswer::Always)
            .unwrap();
        assert_eq!(answer.try_recv(), Ok(files_link::ConsentAnswer::Always));
        assert_eq!(questions.pending().len(), 1);
        assert!(
            questions
                .answer(id, files_link::ConsentAnswer::Deny)
                .is_err(),
            "answered already"
        );
    }
}
