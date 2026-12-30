//! Link in the app (DESIGN FR-17, 7.9): this PC's identity for Settings, Link, the PCs
//! allowed to see and drive it (state.toml), and server mode: the host started and
//! stopped as `link.serve` and `link.relay` say, its consent question asked in the window
//! in front, and the "being viewed" banner while a session runs.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use files_core::{ErrorCode, IpcError};
use files_link::{
    Allowed, ConsentAnswer, ConsentRequest, Host, HostConfig, HostContext, HostEvent, HostSettings,
    Pace, Peer, PeerBook, Peers,
};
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

/// Link's state in main.
pub struct LinkService {
    pub questions: Arc<Questions>,
    settings: watch::Sender<HostSettings>,
    desired: watch::Sender<Option<Serve>>,
    host: Arc<Mutex<Option<Host>>>,
    problem: Arc<Mutex<Option<String>>>,
    viewed: Arc<Mutex<Option<Viewed>>>,
}

impl Default for LinkService {
    fn default() -> Self {
        LinkService {
            questions: Arc::default(),
            settings: watch::Sender::new(HostSettings {
                name: computer_name(),
                take_over: false,
            }),
            desired: watch::Sender::new(None),
            host: Arc::default(),
            problem: Arc::default(),
            viewed: Arc::default(),
        }
    }
}

/// A consent question is waiting: the window in front shows it (`link_consent_pending`).
#[derive(Debug, Clone, Serialize, specta::Type, tauri_specta::Event)]
pub struct LinkConsentAsked;

/// Server mode, the relay or who views this PC changed: Settings reads `link_status`.
#[derive(Debug, Clone, Serialize, specta::Type, tauri_specta::Event)]
pub struct LinkChanged;

fn tell_windows(app: &tauri::AppHandle) {
    if let Err(e) = LinkChanged.emit(app) {
        tracing::warn!(error = %e, "the windows weren't told Link changed");
    }
}

/// The host's settings and server mode as config.toml says now; the reconciler started
/// by `start` does the rest.
pub fn apply_settings(state: &AppState) {
    let config = state.settings.config();
    let next = HostSettings {
        name: computer_name(),
        take_over: config.link.take_over,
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
            Ok(host) => *lock(&state.link.host) = Some(host),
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
            tell_windows(app);
        }
        HostEvent::Ended { session, reason } => {
            tracing::info!(%reason, "a Link session ended");
            let mut viewed = lock(&state.link.viewed);
            if viewed.as_ref().is_some_and(|v| v.session == session) {
                *viewed = None;
            }
            drop(viewed);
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
    use super::*;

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
