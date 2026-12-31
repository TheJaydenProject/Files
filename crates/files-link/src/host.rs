//! The host (DESIGN FR-17, 7.9, 11): one session from the viewer's hello to its end. An
//! unknown PC gets the question "<name> (<fingerprint>) wants to see and drive this PC.
//! Allow once / Always / Deny."; Deny leaves nothing behind and Always pins it. Then the
//! screen streams as H.264 and, while take over is on, the viewer's keyboard and mouse
//! drive this PC (Win+L and Ctrl+Alt+Del refused, with the reason). Everything that
//! touches the real desktop comes through `HostDesk`, so tests run whole sessions with
//! fakes.

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::{MissedTickBehavior, timeout};

use crate::LinkError;
use crate::codec::{InputEvent, Message, MouseButton, Screen, Stats};
use crate::identity::{Identity, fingerprint_of};
use crate::input::{ComboGuard, InputSink};
use crate::noise::{NoiseSession, handshake_responder};
use crate::peers::{Allowed, Peer};
use crate::relay_client::{RelayHost, RelayPace, RelayStatus};
use crate::text::clean_name;
use crate::transport::{Frames, LanListener, TlsConfig};
use crate::video::BitrateControl;

/// What the viewer hears when the host's owner says no.
pub const DENIED: &str = "This PC's owner didn't allow it.";
/// What a second viewer hears while a session runs.
pub const BUSY: &str = "Another PC is viewing this one now.";
/// What the viewer hears when the host stops serving or disconnects it.
pub const ENDED: &str = "This PC ended the session.";
/// What a viewer that may only look is told.
pub const VIEW_ONLY: &str =
    "View only: this PC doesn't let viewers drive it (Take over is off in its Settings, Link).";
/// What the viewer is told when take over is turned on during the session.
pub const TAKE_OVER: &str = "This PC lets you drive it now.";
/// Why a session ends when the viewer stops reading or stops answering stats (DESIGN 10).
pub const STOPPED_ANSWERING: &str = "The viewer stopped answering, so the session ended.";
/// What a PC hears when this PC's owner was asked about other PCs too often just now.
pub const ASKED_TOO_OFTEN: &str =
    "This PC's owner was asked about other PCs a moment ago: try again in a minute.";
const GONE: &str = "The viewer went away.";
/// A clipboard text longer than this is ignored.
const LONGEST_CLIPBOARD: usize = 1024 * 1024;
/// A viewer that hasn't said hello by then is let go.
const HELLO_WITHIN: Duration = Duration::from_secs(10);
/// The most a hello may take before its sender is allowed in.
const HELLO_MOST: usize = 4 * 1024;
/// Connections not yet allowed (shaking hands, saying hello, or being asked about) that a
/// host keeps at once; more meanwhile are closed at once.
const MOST_WAITING: usize = 8;
/// How long `Host::stop` lets sessions say goodbye.
const GOODBYE_WITHIN: Duration = Duration::from_secs(2);

/// The owner's answer to the consent question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsentAnswer {
    Once,
    Always,
    Deny,
}

/// The consent question: who wants to see and drive this PC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsentRequest {
    pub name: String,
    pub fingerprint: String,
    pub public_key: [u8; 32],
}

/// The PCs this one knows (`[[link.peer]]`), as the app keeps them in state.toml.
pub trait PeerBook: Send + Sync {
    /// Whether the PC with `public_key` may see and drive this one without being asked.
    fn allows(&self, public_key: &[u8; 32]) -> bool;
    /// "Always": from now on it isn't asked.
    fn pin(&self, peer: Peer);
    /// A pinned PC connected now.
    fn seen(&self, public_key: &[u8; 32]);
}

/// One access unit of the screen's stream.
#[derive(Debug, Clone, PartialEq)]
pub struct EncodedUnit {
    pub au: Vec<u8>,
    pub keyframe: bool,
    pub ts_us: u64,
    pub encode_ms: f32,
}

/// This PC's screen as an H.264 stream. It lives on the encoder's thread from `open` on,
/// so it needn't move between threads (GPU objects can't).
pub trait ScreenSource {
    /// The picture's size as streamed.
    fn screen(&self) -> Screen;
    /// The next access unit: when the picture changed or a key frame is asked for; None
    /// when nothing changed.
    fn next_unit(&mut self, keyframe: bool) -> io::Result<Option<EncodedUnit>>;
    fn set_bitrate(&mut self, bps: u32);
}

/// This PC's desktop as a session uses it; tests give one that records.
pub trait HostDesk: Send + Sync {
    /// The screen's stream and the input that drives it, for one session. Called on the
    /// thread that then encodes.
    fn open(&self) -> io::Result<(Box<dyn ScreenSource>, Box<dyn InputSink>)>;
    /// Puts text on this PC's clipboard.
    fn set_clipboard(&self, text: &str) -> io::Result<()>;
}

/// What the host lets a viewer do, pushed by the app and read as each session goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostSettings {
    /// This PC's name, as the viewer's window shows it.
    pub name: String,
    /// `link.take_over`: the viewer's keyboard and mouse drive this PC.
    pub take_over: bool,
    /// This PC's screens are blanked while a session runs: the viewer is told.
    pub blank: bool,
}

/// What the app hears of sessions.
#[derive(Debug, Clone, PartialEq)]
pub enum HostEvent {
    /// A session began: the "being viewed" banner shows.
    Started {
        session: u64,
        name: String,
        fingerprint: String,
    },
    Ended {
        session: u64,
        reason: String,
    },
    /// Both sides' numbers, about once a second.
    Stats {
        session: u64,
        stats: Stats,
    },
}

/// The session's timings, and how often the person at this PC is asked.
#[derive(Debug, Clone, Copy)]
pub struct Pace {
    /// A frame is asked for this often (30 a second).
    pub frame: Duration,
    /// Stats go this often.
    pub stats: Duration,
    /// The consent question waits this long, then counts as Deny.
    pub consent: Duration,
    /// A message not out to the network within this ends the session.
    pub send_within: Duration,
    /// The viewer answers each stats at once: none for this long ends the session.
    pub answer_within: Duration,
    /// A PC refused (Deny, no answer, or gone before the answer) isn't asked about again
    /// for this long.
    pub refuse_for: Duration,
    /// Questions asked in any minute, whichever PCs ask.
    pub questions_a_minute: usize,
    /// Questions asked in any minute for PCs from one LAN address.
    pub questions_a_minute_from_one_address: usize,
}

impl Default for Pace {
    fn default() -> Self {
        Pace {
            frame: Duration::from_millis(33),
            stats: Duration::from_secs(1),
            consent: Duration::from_secs(60),
            send_within: Duration::from_secs(5),
            answer_within: Duration::from_secs(10),
            refuse_for: Duration::from_secs(180),
            questions_a_minute: 4,
            questions_a_minute_from_one_address: 2,
        }
    }
}

/// Asks the person at this PC the consent question; the answer comes on the receiver. The
/// host drops the receiver when it stops waiting (the viewer left), so the app can take
/// the question down.
pub type AskConsent = Arc<dyn Fn(ConsentRequest) -> oneshot::Receiver<ConsentAnswer> + Send + Sync>;
/// Hears each session's events. Refusing `Started` (the being-viewed banner couldn't
/// show) ends that session before anything streams, with the reason given.
pub type HostEvents = Arc<dyn Fn(HostEvent) -> Result<(), String> + Send + Sync>;

/// Everything a session needs from the app.
#[derive(Clone)]
pub struct HostContext {
    pub peers: Arc<dyn PeerBook>,
    pub ask: AskConsent,
    pub settings: watch::Receiver<HostSettings>,
    pub events: HostEvents,
    pub desk: Arc<dyn HostDesk>,
    pub pace: Pace,
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The session under way, if any, and the key of the PC it serves.
type Held = Option<(u64, [u8; 32])>;
/// The questions asked in the last minute: when, and for a PC from which LAN address.
type AskedLately = Vec<(Instant, Option<IpAddr>)>;

/// The sessions of one host: one at a time (its question included) with the PC it
/// serves, a few connections not yet allowed, the PCs refused lately, the questions
/// asked lately, and a way to end them all.
#[derive(Clone)]
pub struct Sessions {
    held: Arc<Mutex<Held>>,
    ended: Arc<watch::Sender<u64>>,
    waiting: Arc<AtomicUsize>,
    refused: Arc<Mutex<HashMap<[u8; 32], Instant>>>,
    asked: Arc<Mutex<AskedLately>>,
}

impl Default for Sessions {
    fn default() -> Self {
        Sessions {
            held: Arc::new(Mutex::new(None)),
            ended: Arc::new(watch::Sender::new(0)),
            waiting: Arc::new(AtomicUsize::new(0)),
            refused: Arc::new(Mutex::new(HashMap::new())),
            asked: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

/// Every session in this process gets a number of its own, whichever host serves it: a
/// late `Ended` from a host just stopped can't end the next host's session.
static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);

fn next_session() -> u64 {
    NEXT_SESSION.fetch_add(1, Ordering::SeqCst)
}

/// A place among the connections not yet allowed; it frees itself when dropped.
struct WaitingSlot(Arc<AtomicUsize>);

impl Drop for WaitingSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The one session's place; it frees itself when dropped, however the session ends.
struct HeldSlot {
    sessions: Sessions,
    session: u64,
}

impl Drop for HeldSlot {
    fn drop(&mut self) {
        let mut held = lock(&self.sessions.held);
        if held.is_some_and(|(session, _)| session == self.session) {
            *held = None;
        }
    }
}

impl Sessions {
    fn take(&self, session: u64, peer: [u8; 32]) -> Option<HeldSlot> {
        let mut held = lock(&self.held);
        if held.is_some() {
            return None;
        }
        *held = Some((session, peer));
        Some(HeldSlot {
            sessions: self.clone(),
            session,
        })
    }

    /// A place among the connections not yet allowed; None when all are taken.
    fn waiting_slot(&self) -> Option<WaitingSlot> {
        self.waiting
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |now| {
                (now < MOST_WAITING).then_some(now + 1)
            })
            .ok()
            .map(|_| WaitingSlot(Arc::clone(&self.waiting)))
    }

    /// Whether `peer` was refused less than `within` ago.
    fn refused_lately(&self, peer: &[u8; 32], within: Duration) -> bool {
        let mut refused = lock(&self.refused);
        refused.retain(|_, at| at.elapsed() < within);
        refused.contains_key(peer)
    }

    fn refuse(&self, peer: [u8; 32]) {
        lock(&self.refused).insert(peer, Instant::now());
    }

    /// Whether the person at this PC may be asked about a PC from `from` now, counting
    /// it when so: a few questions a minute in all, and fewer for one LAN address, so PCs
    /// with new keys each time can't keep pulling Files to the front or keep the PCs it
    /// allows out with "busy".
    fn may_ask(&self, from: Option<IpAddr>, pace: &Pace) -> bool {
        let mut asked = lock(&self.asked);
        asked.retain(|(at, _)| at.elapsed() < Duration::from_secs(60));
        let from_there = from.map_or(0, |from| {
            asked.iter().filter(|(_, at)| *at == Some(from)).count()
        });
        if asked.len() >= pace.questions_a_minute
            || from_there >= pace.questions_a_minute_from_one_address
        {
            return false;
        }
        asked.push((Instant::now(), from));
        true
    }

    /// Whether a session (or its question) is under way.
    pub fn is_busy(&self) -> bool {
        lock(&self.held).is_some()
    }

    /// Ends every session now: each says goodbye to its viewer.
    pub fn end_all(&self) {
        self.ended.send_modify(|n| *n = n.wrapping_add(1));
    }

    /// Ends the session under way when it is `peer`'s (a PC just forgotten).
    pub fn end_peer(&self, peer: &[u8; 32]) {
        let serving = lock(&self.held).is_some_and(|(_, held)| held == *peer);
        if serving {
            self.end_all();
        }
    }
}

/// Waits until the sessions are told to end; forever when no one can tell them.
async fn told_to_end(ended: &mut watch::Receiver<u64>) {
    if ended.changed().await.is_err() {
        std::future::pending::<()>().await;
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// Says goodbye with `reason`, giving the network at most `within`.
async fn bye(session: &mut NoiseSession, reason: &str, within: Duration) {
    let goodbye = Message::Bye {
        reason: reason.to_owned(),
    };
    let _ = timeout(within, session.send(&goodbye)).await;
}

/// Serves one viewer's connection to its end; `from`, its address on the LAN (None
/// through the relay).
pub async fn serve_session(
    frames: Frames,
    me: Arc<Identity>,
    context: HostContext,
    id: u64,
    sessions: Sessions,
    from: Option<IpAddr>,
) {
    // A few connections not yet allowed at once: the rest close before anything else.
    let Some(waiting) = sessions.waiting_slot() else {
        return;
    };
    let mut ended = sessions.ended.subscribe();
    let Ok(mut session) = handshake_responder(frames, &me).await else {
        return;
    };
    let name = match timeout(HELLO_WITHIN, session.recv_within(HELLO_MOST)).await {
        Ok(Ok(Message::Hello { name, .. })) => clean_name(&name),
        _ => {
            session.close();
            return;
        }
    };
    let Some(_held) = sessions.take(id, session.remote_public_key()) else {
        bye(&mut session, BUSY, context.pace.send_within).await;
        session.close();
        return;
    };
    run(
        &mut session,
        &name,
        &context,
        id,
        &mut ended,
        &sessions,
        waiting,
        from,
    )
    .await;
    session.close();
}

/// What became of the consent question.
enum Asked {
    Answer(ConsentAnswer),
    /// No answer in time, or the question went away.
    Unanswered,
    /// The host stopped serving, or Disconnect.
    Ended,
    /// The viewer left meanwhile: the question is withdrawn.
    ViewerLeft,
}

/// Asks the person at this PC about the viewer, reading the viewer meanwhile: what it
/// sends before it is allowed in is dropped, and its leaving withdraws the question (the
/// answer's channel is dropped with this future).
async fn ask(
    session: &mut NoiseSession,
    request: ConsentRequest,
    within: Duration,
    ended: &mut watch::Receiver<u64>,
    context: &HostContext,
) -> Asked {
    let answer = timeout(within, (context.ask)(request));
    tokio::pin!(answer);
    loop {
        tokio::select! {
            answer = &mut answer => {
                return match answer {
                    Ok(Ok(answer)) => Asked::Answer(answer),
                    _ => Asked::Unanswered,
                };
            }
            () = told_to_end(ended) => return Asked::Ended,
            // As small as its hello until it is let in (R10).
            message = session.recv_within(HELLO_MOST) => match message {
                Ok(Message::Bye { .. }) | Err(_) => return Asked::ViewerLeft,
                Ok(_) => {}
            },
        }
    }
}

/// Tells the app a session ended however it ends: a normal return, an abort (`Host::stop`
/// running out of time) or a panic. Without it, the banner, the black screens and the
/// ignored input would outlive the session.
struct EndedGuard {
    events: HostEvents,
    session: u64,
    reason: Option<String>,
}

impl Drop for EndedGuard {
    fn drop(&mut self) {
        let reason = self.reason.take().unwrap_or_else(|| ENDED.to_owned());
        let _ = (self.events)(HostEvent::Ended {
            session: self.session,
            reason,
        });
    }
}

/// The consent question (unless the viewer is pinned, or was refused lately, or the
/// person here was asked too often just now), then the stream.
#[allow(clippy::too_many_arguments)]
async fn run(
    session: &mut NoiseSession,
    name: &str,
    context: &HostContext,
    id: u64,
    ended: &mut watch::Receiver<u64>,
    sessions: &Sessions,
    waiting: WaitingSlot,
    from: Option<IpAddr>,
) {
    let viewer = session.remote_public_key();
    let fingerprint = fingerprint_of(&viewer);
    let within = context.pace.send_within;
    if context.peers.allows(&viewer) {
        context.peers.seen(&viewer);
    } else if sessions.refused_lately(&viewer, context.pace.refuse_for) {
        // Refused a moment ago: not asked again yet, so a PC can't keep pulling Files to
        // the front with the question.
        bye(session, DENIED, within).await;
        return;
    } else if !sessions.may_ask(from, &context.pace) {
        bye(session, ASKED_TOO_OFTEN, within).await;
        return;
    } else {
        let request = ConsentRequest {
            name: name.to_owned(),
            fingerprint: fingerprint.clone(),
            public_key: viewer,
        };
        match ask(session, request, context.pace.consent, ended, context).await {
            Asked::Answer(ConsentAnswer::Once) => {}
            Asked::Answer(ConsentAnswer::Always) => {
                context
                    .peers
                    .pin(Peer::new(viewer, name, Allowed::Always, Some(now_ms())));
            }
            Asked::Answer(ConsentAnswer::Deny) | Asked::Unanswered => {
                sessions.refuse(viewer);
                bye(session, DENIED, within).await;
                return;
            }
            Asked::Ended => {
                bye(session, ENDED, within).await;
                return;
            }
            // Leaving before the answer counts as no answer (R4).
            Asked::ViewerLeft => {
                sessions.refuse(viewer);
                return;
            }
        }
    }
    // Allowed: no longer one of the connections waiting.
    drop(waiting);
    // Made before Started is told, so a Started handler that breaks still hears the end.
    let mut ending = EndedGuard {
        events: Arc::clone(&context.events),
        session: id,
        reason: None,
    };
    let started = (context.events)(HostEvent::Started {
        session: id,
        name: name.to_owned(),
        fingerprint,
    });
    if let Err(reason) = started {
        bye(session, &reason, within).await;
        ending.reason = Some(reason);
        return;
    }
    ending.reason = Some(stream(session, context, id, ended).await);
}

/// What the encoder thread is asked for.
struct Want {
    keyframe: bool,
    bitrate: Option<u32>,
}

/// The screen's encoder, on a thread of its own: a request in, an access unit out.
struct Encoder {
    wants: std::sync::mpsc::Sender<Want>,
    units: mpsc::Receiver<io::Result<Option<EncodedUnit>>>,
}

impl Encoder {
    /// Opens `desk` on the encoder's thread (as Slice 9's recorder makes its capture on
    /// its own thread): the encoder, the screen's size, and the input that drives it.
    async fn start(desk: Arc<dyn HostDesk>) -> io::Result<(Encoder, Screen, Box<dyn InputSink>)> {
        let (wants, asked) = std::sync::mpsc::channel::<Want>();
        let (unit_tx, units) = mpsc::channel(1);
        let (opened_tx, opened) = oneshot::channel();
        std::thread::Builder::new()
            .name("link-encoder".into())
            .spawn(move || {
                let (mut source, input) = match desk.open() {
                    Ok(opened) => opened,
                    Err(e) => {
                        let _ = opened_tx.send(Err(e));
                        return;
                    }
                };
                if opened_tx.send(Ok((source.screen(), input))).is_err() {
                    return;
                }
                for want in asked {
                    if let Some(bps) = want.bitrate {
                        source.set_bitrate(bps);
                    }
                    if unit_tx
                        .blocking_send(source.next_unit(want.keyframe))
                        .is_err()
                    {
                        break;
                    }
                }
            })?;
        let (screen, input) = opened
            .await
            .map_err(|_| io::Error::other("the encoder's thread ended"))??;
        Ok((Encoder { wants, units }, screen, input))
    }

    /// Asks for the next frame; false once the encoder is gone.
    fn ask(&self, keyframe: bool, bitrate: Option<u32>) -> bool {
        self.wants.send(Want { keyframe, bitrate }).is_ok()
    }
}

/// The input that drives this PC, remembering what it holds down, so a session that ends
/// mid-press (the viewer gone, take over turned off, an abort) never leaves a key or a
/// button down here.
struct HeldInput {
    sink: Box<dyn InputSink>,
    keys: Vec<(u16, bool)>,
    buttons: Vec<MouseButton>,
    at: (u16, u16),
}

impl HeldInput {
    fn new(sink: Box<dyn InputSink>) -> HeldInput {
        HeldInput {
            sink,
            keys: Vec::new(),
            buttons: Vec::new(),
            at: (0, 0),
        }
    }

    fn apply(&mut self, event: &InputEvent) -> io::Result<()> {
        match *event {
            InputEvent::Key {
                scan,
                extended,
                down,
            } => {
                let key = (scan, extended);
                self.keys.retain(|held| *held != key);
                if down {
                    self.keys.push(key);
                }
            }
            InputEvent::Mouse { x, y, button, down } => {
                self.at = (x, y);
                if let Some(button) = button {
                    self.buttons.retain(|held| *held != button);
                    if down {
                        self.buttons.push(button);
                    }
                }
            }
            InputEvent::Wheel { .. } => {}
        }
        self.sink.apply(event)
    }

    /// Lets go of every key, then every button, still held.
    fn release_all(&mut self) {
        for (scan, extended) in std::mem::take(&mut self.keys).into_iter().rev() {
            let _ = self.sink.apply(&InputEvent::Key {
                scan,
                extended,
                down: false,
            });
        }
        let (x, y) = self.at;
        for button in std::mem::take(&mut self.buttons) {
            let _ = self.sink.apply(&InputEvent::Mouse {
                x,
                y,
                button: Some(button),
                down: false,
            });
        }
    }
}

impl Drop for HeldInput {
    fn drop(&mut self) {
        self.release_all();
    }
}

/// Why the stream stopped sending.
enum Stop {
    Gone,
    TooSlow,
    Told,
}

impl Stop {
    fn reason(&self) -> String {
        match self {
            Stop::Gone => GONE,
            Stop::TooSlow => STOPPED_ANSWERING,
            Stop::Told => ENDED,
        }
        .to_owned()
    }
}

/// Sends `message` unless the network takes longer than `within`, or the session is told
/// to end meanwhile. After a stop the session may be halfway through a message, so it
/// closes and says nothing more.
async fn deliver(
    session: &mut NoiseSession,
    message: &Message,
    within: Duration,
    ended: &mut watch::Receiver<u64>,
) -> Result<(), Stop> {
    tokio::select! {
        sent = timeout(within, session.send(message)) => match sent {
            Ok(Ok(())) => Ok(()),
            Ok(Err(_)) => Err(Stop::Gone),
            Err(_) => Err(Stop::TooSlow),
        },
        () = told_to_end(ended) => Err(Stop::Told),
    }
}

/// The stream: video out, input in, stats both ways, until either side ends it, the
/// viewer stops reading or answering, or the session is told to end. Its end in words.
async fn stream(
    session: &mut NoiseSession,
    context: &HostContext,
    id: u64,
    ended: &mut watch::Receiver<u64>,
) -> String {
    let pace = context.pace;
    let within = pace.send_within;
    let started = tokio::select! {
        started = Encoder::start(Arc::clone(&context.desk)) => started,
        () = told_to_end(ended) => {
            bye(session, ENDED, within).await;
            return ENDED.into();
        }
    };
    let (mut encoder, screen, input) = match started {
        Ok(started) => started,
        Err(e) => {
            let reason = format!("This PC couldn't show its screen: {e}");
            bye(session, &reason, within).await;
            return reason;
        }
    };
    let mut input = HeldInput::new(input);
    macro_rules! say {
        ($message:expr) => {
            if let Err(stop) = deliver(session, &$message, within, ended).await {
                session.close();
                return stop.reason();
            }
        };
    }
    let mut settings = context.settings.clone();
    let (host_name, mut take_over, mut blank) = {
        let now = settings.borrow_and_update();
        (now.name.clone(), now.take_over, now.blank)
    };
    say!(Message::Hello {
        name: host_name,
        screens: vec![screen],
    });
    say!(Message::Access { take_over });
    if !take_over {
        say!(Message::Notice {
            text: VIEW_ONLY.into(),
        });
    }
    if blank {
        say!(Message::Blank { on: true });
    }
    let mut frame_tick = tokio::time::interval(pace.frame);
    frame_tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let stats_every = pace.stats;
    let mut stats_tick =
        tokio::time::interval_at(tokio::time::Instant::now() + stats_every, stats_every);
    // The first frame is a key frame.
    let mut waiting = encoder.ask(true, None);
    let mut guard = ComboGuard::default();
    let mut bitrate = BitrateControl::default();
    let mut new_bitrate = None;
    let mut stats_sent: Option<Instant> = None;
    let mut last_answer = Instant::now();
    // Input counts only once the viewer has answered a stats message: what it sent before
    // (while its owner was asked, say) is dropped, never queued for the moment of Allow.
    let mut armed = false;
    let mut last = Stats::default();
    let (mut frames, mut bytes) = (0u32, 0u64);
    loop {
        tokio::select! {
            unit = encoder.units.recv() => {
                waiting = false;
                match unit {
                    Some(Ok(Some(unit))) => {
                        frames += 1;
                        bytes += unit.au.len() as u64;
                        last.encode_ms = unit.encode_ms;
                        say!(Message::Video {
                            screen: 0,
                            ts: unit.ts_us,
                            keyframe: unit.keyframe,
                            au: unit.au,
                        });
                    }
                    Some(Ok(None)) => {}
                    Some(Err(e)) => {
                        let reason = format!("This PC's screen stopped: {e}");
                        bye(session, &reason, within).await;
                        return reason;
                    }
                    None => return "This PC's screen stopped.".into(),
                }
            }
            _ = frame_tick.tick() => {
                // One frame in flight: a new one only once the last has gone out.
                if !waiting && session.queued() == 0 {
                    waiting = encoder.ask(false, new_bitrate.take());
                }
            }
            _ = stats_tick.tick() => {
                if last_answer.elapsed() > pace.answer_within {
                    session.close();
                    return STOPPED_ANSWERING.into();
                }
                let seconds = stats_every.as_secs_f32().max(0.001);
                last.fps = (frames as f32 / seconds).round() as u32;
                last.kbps = (bytes as f32 * 8.0 / 1000.0 / seconds).round() as u32;
                (frames, bytes) = (0, 0);
                say!(Message::Stats(last));
                stats_sent = Some(Instant::now());
            }
            changed = settings.changed() => {
                if changed.is_ok() {
                    let (now_takes_over, now_blank) = {
                        let now = settings.borrow_and_update();
                        (now.take_over, now.blank)
                    };
                    if now_takes_over != take_over {
                        take_over = now_takes_over;
                        if !take_over {
                            input.release_all();
                        }
                        say!(Message::Access { take_over });
                        let text = if take_over { TAKE_OVER } else { VIEW_ONLY };
                        say!(Message::Notice { text: text.into() });
                    }
                    if now_blank != blank {
                        blank = now_blank;
                        say!(Message::Blank { on: blank });
                    }
                }
            }
            () = told_to_end(ended) => {
                bye(session, ENDED, within).await;
                return ENDED.into();
            }
            message = session.recv() => match message {
                Ok(Message::Input(event)) => {
                    if !armed || !take_over {
                        continue;
                    }
                    match guard.check(&event) {
                        Ok(()) => {
                            // A refused injection (an admin window in front) is the
                            // viewer's to see on screen, not a reason to end.
                            let _ = input.apply(&event);
                        }
                        Err(reason) => say!(Message::Notice { text: reason.into() }),
                    }
                }
                Ok(Message::Clipboard { text }) => {
                    if armed && take_over && text.len() <= LONGEST_CLIPBOARD {
                        let _ = context.desk.set_clipboard(&text);
                    }
                }
                Ok(Message::Stats(theirs)) => {
                    last_answer = Instant::now();
                    if let Some(sent) = stats_sent.take() {
                        armed = true;
                        last.rtt_ms = u32::try_from(sent.elapsed().as_millis()).unwrap_or(u32::MAX);
                        if let Some(bps) = bitrate.on_round_trip(last.rtt_ms, Instant::now()) {
                            new_bitrate = Some(bps);
                        }
                    }
                    let both = Stats { decode_ms: theirs.decode_ms, ..last };
                    let _ = (context.events)(HostEvent::Stats { session: id, stats: both });
                }
                Ok(Message::Bye { .. }) => return "The viewer ended the session.".into(),
                // Hello again, video, blank, access: not the viewer's to send.
                Ok(_) => {}
                Err(LinkError::Closed) => return GONE.into(),
                Err(e) => return e.to_string(),
            },
        }
    }
}

/// Where a host listens.
#[derive(Clone)]
pub struct HostConfig {
    /// The LAN address (port 47770 on every interface; 127.0.0.1 port 0 in tests).
    pub lan: Option<SocketAddr>,
    /// The relay to wait at, and its TLS settings (None: Windows' own check).
    pub relay: Option<(String, Option<TlsConfig>)>,
    /// How the host notices a silent relay, and waits after another socket took its place.
    pub relay_pace: RelayPace,
}

/// Server mode: viewers on the LAN and through the relay, one session at a time.
pub struct Host {
    lan_address: Option<SocketAddr>,
    relay_status: Option<watch::Receiver<RelayStatus>>,
    relay_online: Option<watch::Receiver<Vec<String>>>,
    sessions: Sessions,
    tasks: Vec<JoinHandle<()>>,
}

impl Host {
    /// Starts serving as `me`.
    pub async fn start(
        me: Arc<Identity>,
        config: HostConfig,
        context: HostContext,
    ) -> io::Result<Host> {
        let sessions = Sessions::default();
        let mut tasks = Vec::new();
        let mut lan_address = None;
        if let Some(address) = config.lan {
            let mut listener = LanListener::bind(address).await?;
            lan_address = Some(listener.local_addr()?);
            let (me, context, sessions) = (Arc::clone(&me), context.clone(), sessions.clone());
            tasks.push(tokio::spawn(async move {
                let mut running = JoinSet::new();
                loop {
                    tokio::select! {
                        accepted = listener.accept() => {
                            let Ok((frames, from)) = accepted else { break };
                            let id = next_session();
                            running.spawn(serve_session(frames, Arc::clone(&me), context.clone(), id, sessions.clone(), Some(from.ip())));
                        }
                        Some(_) = running.join_next(), if !running.is_empty() => {}
                    }
                }
            }));
        }
        let (mut relay_status, mut relay_online) = (None, None);
        if let Some((url, tls)) = config.relay {
            let mut relay = RelayHost::start_with(url, Arc::clone(&me), tls, config.relay_pace);
            relay_status = Some(relay.watch_status());
            relay_online = Some(relay.watch_online());
            let (me, context, sessions) = (Arc::clone(&me), context.clone(), sessions.clone());
            tasks.push(tokio::spawn(async move {
                let mut running = JoinSet::new();
                loop {
                    tokio::select! {
                        next = relay.next() => {
                            let Some((_from, frames)) = next else { break };
                            let id = next_session();
                            running.spawn(serve_session(frames, Arc::clone(&me), context.clone(), id, sessions.clone(), None));
                        }
                        Some(_) = running.join_next(), if !running.is_empty() => {}
                    }
                }
            }));
        }
        Ok(Host {
            lan_address,
            relay_status,
            relay_online,
            sessions,
            tasks,
        })
    }

    /// Where viewers on the LAN reach it.
    pub fn lan_address(&self) -> Option<SocketAddr> {
        self.lan_address
    }

    /// Where it stands with the relay; None without one.
    pub fn relay_status(&self) -> Option<RelayStatus> {
        self.relay_status.as_ref().map(|s| s.borrow().clone())
    }

    /// Hears each change of the relay status.
    pub fn watch_relay(&self) -> Option<watch::Receiver<RelayStatus>> {
        self.relay_status.clone()
    }

    /// The other PCs waiting at the relay ("Online at the relay").
    pub fn relay_online(&self) -> Vec<String> {
        self.relay_online
            .as_ref()
            .map(|o| o.borrow().clone())
            .unwrap_or_default()
    }

    /// Hears each change of who waits at the relay.
    pub fn watch_online(&self) -> Option<watch::Receiver<Vec<String>>> {
        self.relay_online.clone()
    }

    /// Whether a session (or its question) is under way.
    pub fn is_busy(&self) -> bool {
        self.sessions.is_busy()
    }

    /// Ends the sessions running now ("Disconnect"); it goes on listening.
    pub fn disconnect(&self) {
        self.sessions.end_all();
    }

    /// Ends the session under way when it is `peer`'s: a PC just forgotten in Settings.
    pub fn end_peer(&self, peer: &[u8; 32]) {
        self.sessions.end_peer(peer);
    }

    /// Stops serving: running sessions say goodbye and end, then the listeners close. Once
    /// it returns the LAN port is free again, so a host started next can take it.
    pub async fn stop(mut self) {
        self.sessions.end_all();
        let until = Instant::now() + GOODBYE_WITHIN;
        while self.sessions.is_busy() && Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let tasks = std::mem::take(&mut self.tasks);
        for task in &tasks {
            task.abort();
        }
        for task in tasks {
            let _ = task.await;
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::time::Instant;

    use super::*;
    use crate::{InputEvent, MouseButton, Peers, handshake_initiator};

    /// The PCs allowed, in memory.
    #[derive(Default)]
    struct Book(Mutex<Peers>);

    impl PeerBook for Book {
        fn allows(&self, public_key: &[u8; 32]) -> bool {
            self.0.lock().unwrap().allows(public_key)
        }
        fn pin(&self, peer: Peer) {
            self.0.lock().unwrap().pin(peer);
        }
        fn seen(&self, public_key: &[u8; 32]) {
            self.0.lock().unwrap().seen(public_key, 1);
        }
    }

    /// A 640 x 360 screen whose access units carry their number.
    struct NumberedScreen(u64);

    impl ScreenSource for NumberedScreen {
        fn screen(&self) -> Screen {
            Screen {
                width: 640,
                height: 360,
            }
        }
        fn next_unit(&mut self, keyframe: bool) -> io::Result<Option<EncodedUnit>> {
            self.0 += 1;
            Ok(Some(EncodedUnit {
                au: vec![0, 0, 0, 1, if keyframe { 0x65 } else { 0x41 }, self.0 as u8],
                keyframe,
                ts_us: self.0 * 33_333,
                encode_ms: 1.5,
            }))
        }
        fn set_bitrate(&mut self, _bps: u32) {}
    }

    struct Recorder(Arc<Mutex<Vec<InputEvent>>>);

    impl InputSink for Recorder {
        fn apply(&mut self, event: &InputEvent) -> io::Result<()> {
            self.0.lock().unwrap().push(*event);
            Ok(())
        }
    }

    /// This PC's desk as tests see it: a numbered screen, and input and clipboard that
    /// record instead of reaching Windows.
    #[derive(Default, Clone)]
    struct TestDesk {
        input: Arc<Mutex<Vec<InputEvent>>>,
        clipboard: Arc<Mutex<Vec<String>>>,
    }

    impl HostDesk for TestDesk {
        fn open(&self) -> io::Result<(Box<dyn ScreenSource>, Box<dyn InputSink>)> {
            Ok((
                Box::new(NumberedScreen(0)),
                Box::new(Recorder(Arc::clone(&self.input))),
            ))
        }
        fn set_clipboard(&self, text: &str) -> io::Result<()> {
            self.clipboard.lock().unwrap().push(text.to_owned());
            Ok(())
        }
    }

    /// What a test looks at afterwards.
    struct Probe {
        book: Arc<Book>,
        desk: TestDesk,
        asked: Arc<Mutex<Vec<ConsentRequest>>>,
        /// The questions not answered at once (`answer` None), to answer later.
        waiting: Arc<Mutex<Vec<oneshot::Sender<ConsentAnswer>>>>,
        events: Arc<Mutex<Vec<HostEvent>>>,
        settings: watch::Sender<HostSettings>,
    }

    /// A host context whose question is answered `answer` at once (None: never).
    fn context(answer: Option<ConsentAnswer>, take_over: bool) -> (HostContext, Probe) {
        let book = Arc::new(Book::default());
        let desk = TestDesk::default();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let events = Arc::new(Mutex::new(Vec::new()));
        let (settings_tx, settings) = watch::channel(HostSettings {
            name: "office-pc".into(),
            take_over,
            blank: false,
        });
        let (recorded, heard) = (Arc::clone(&asked), Arc::clone(&events));
        let waiting = Arc::new(Mutex::new(Vec::new()));
        let unanswered = Arc::clone(&waiting);
        let context = HostContext {
            peers: Arc::clone(&book) as Arc<dyn PeerBook>,
            ask: Arc::new(move |request| {
                recorded.lock().unwrap().push(request);
                let (tx, rx) = oneshot::channel();
                match answer {
                    Some(answer) => {
                        let _ = tx.send(answer);
                    }
                    None => unanswered.lock().unwrap().push(tx),
                }
                rx
            }),
            settings,
            events: Arc::new(move |event| {
                heard.lock().unwrap().push(event);
                Ok(())
            }),
            desk: Arc::new(desk.clone()),
            pace: Pace {
                frame: Duration::from_millis(20),
                stats: Duration::from_millis(150),
                consent: Duration::from_millis(300),
                send_within: Duration::from_secs(5),
                answer_within: Duration::from_secs(10),
                refuse_for: Duration::from_secs(60),
                // Tests ask many questions from 127.0.0.1; those of the limits set them.
                questions_a_minute: 1_000,
                questions_a_minute_from_one_address: 1_000,
            },
        };
        let probe = Probe {
            book,
            desk,
            asked,
            waiting,
            events,
            settings: settings_tx,
        };
        (context, probe)
    }

    /// A viewer that has said hello as `name`, and the host's task serving it.
    async fn viewer(
        context: &HostContext,
        who: &Identity,
        name: &str,
    ) -> (NoiseSession, tokio::task::JoinHandle<()>) {
        viewer_with(context, who, name, Sessions::default()).await
    }

    /// `viewer`, served as one of `sessions` (one host's).
    async fn viewer_with(
        context: &HostContext,
        who: &Identity,
        name: &str,
        sessions: Sessions,
    ) -> (NoiseSession, tokio::task::JoinHandle<()>) {
        viewer_from(context, who, name, sessions, None).await
    }

    /// `viewer_with`, connecting from `from` on the LAN.
    async fn viewer_from(
        context: &HostContext,
        who: &Identity,
        name: &str,
        sessions: Sessions,
        from: Option<IpAddr>,
    ) -> (NoiseSession, tokio::task::JoinHandle<()>) {
        let host = Arc::new(Identity::from_seed([50; 32]));
        let (near, far) = Frames::memory_pair();
        let serving = tokio::spawn(serve_session(far, host, context.clone(), 1, sessions, from));
        let mut session = handshake_initiator(near, who).await.unwrap();
        let hello = Message::Hello {
            name: name.into(),
            screens: vec![],
        };
        session.send(&hello).await.unwrap();
        (session, serving)
    }

    /// Answers the host's first stats, as a real viewer does at once: from then on the
    /// host takes its input.
    async fn arm(session: &mut NoiseSession) {
        loop {
            if let Message::Stats(_) = session.recv().await.unwrap() {
                session
                    .send(&Message::Stats(Stats::default()))
                    .await
                    .unwrap();
                return;
            }
        }
    }

    fn mouse(x: u16, y: u16, button: Option<MouseButton>, down: bool) -> Message {
        Message::Input(InputEvent::Mouse { x, y, button, down })
    }

    #[tokio::test]
    async fn a_host_restarts_on_its_port_at_once() {
        // As the reconciler does when the relay changes: stop, then the same port again.
        let (context, _probe) = context(Some(ConsentAnswer::Once), true);
        let me = Arc::new(Identity::from_seed([62; 32]));
        let config = |lan| HostConfig {
            lan: Some(lan),
            relay: None,
            relay_pace: RelayPace::default(),
        };
        let first = Host::start(
            Arc::clone(&me),
            config("127.0.0.1:0".parse().unwrap()),
            context.clone(),
        )
        .await
        .unwrap();
        let address = first.lan_address().unwrap();
        first.stop().await;
        let second = Host::start(me, config(address), context).await;
        assert!(second.is_ok(), "{:?}", second.err());
    }

    #[tokio::test]
    async fn input_sent_before_consent_is_dropped() {
        // A viewer can't queue keystrokes and a clipboard for the moment Allow is clicked.
        let (mut context, probe) = context(None, true);
        context.pace.consent = Duration::from_secs(10);
        let laptop = Identity::from_seed([63; 32]);
        let (mut session, _serving) = viewer(&context, &laptop, "laptop").await;
        session.send(&key(0x1E, false, true)).await.unwrap();
        session
            .send(&Message::Clipboard {
                text: "early".into(),
            })
            .await
            .unwrap();
        until("the owner is asked", || {
            !probe.waiting.lock().unwrap().is_empty()
        })
        .await;
        let answer = probe.waiting.lock().unwrap().remove(0);
        answer.send(ConsentAnswer::Once).unwrap();
        assert!(matches!(session.recv().await, Ok(Message::Hello { .. })));
        arm(&mut session).await;
        session.send(&key(0x30, false, true)).await.unwrap();
        until("the key after arming reached Windows", || {
            !probe.desk.input.lock().unwrap().is_empty()
        })
        .await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(
            probe.desk.input.lock().unwrap().clone(),
            [InputEvent::Key {
                scan: 0x30,
                extended: false,
                down: true
            }],
            "the key sent before Allow never reached Windows"
        );
        assert!(probe.desk.clipboard.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_hello_over_four_kib_is_refused_before_anyone_is_asked() {
        let (context, probe) = context(Some(ConsentAnswer::Once), true);
        let laptop = Identity::from_seed([64; 32]);
        let (mut session, serving) = viewer(&context, &laptop, &"x".repeat(10_000)).await;
        assert!(session.recv().await.is_err(), "the host hung up");
        serving.await.unwrap();
        assert!(probe.asked.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_ninth_viewer_still_to_say_hello_is_turned_away() {
        // On the LAN (127.0.0.1 port 0): eight connections not yet allowed are all the
        // host keeps; the next is closed before anything else.
        let (context, probe) = context(None, true);
        let host = Host::start(
            Arc::new(Identity::from_seed([65; 32])),
            HostConfig {
                lan: Some("127.0.0.1:0".parse().unwrap()),
                relay: None,
                relay_pace: RelayPace::default(),
            },
            context,
        )
        .await
        .unwrap();
        let address = host.lan_address().unwrap().to_string();
        let mut quiet = Vec::new();
        for seed in 0..8u8 {
            let me = Identity::from_seed([100 + seed; 32]);
            let frames = crate::dial_lan(&address).await.unwrap();
            quiet.push(handshake_initiator(frames, &me).await.unwrap());
        }
        let me = Identity::from_seed([66; 32]);
        let frames = crate::dial_lan(&address).await.unwrap();
        let ninth = tokio::time::timeout(Duration::from_secs(3), async {
            let mut session = handshake_initiator(frames, &me).await?;
            let hello = Message::Hello {
                name: "ninth".into(),
                screens: vec![],
            };
            session.send(&hello).await?;
            session.recv().await
        })
        .await;
        assert!(matches!(ninth, Ok(Err(_))), "{ninth:?}");
        assert!(probe.asked.lock().unwrap().is_empty(), "nobody was asked");
        drop(quiet);
    }

    #[tokio::test]
    async fn keys_and_buttons_held_at_the_end_are_let_go() {
        let (context, probe) = context(Some(ConsentAnswer::Once), true);
        let laptop = Identity::from_seed([67; 32]);
        let (mut session, serving) = viewer(&context, &laptop, "laptop").await;
        assert!(matches!(session.recv().await, Ok(Message::Hello { .. })));
        arm(&mut session).await;
        session.send(&key(0x1D, false, true)).await.unwrap();
        session
            .send(&mouse(100, 200, Some(MouseButton::Left), true))
            .await
            .unwrap();
        until("Ctrl and the button reached Windows", || {
            probe.desk.input.lock().unwrap().len() == 2
        })
        .await;
        // The viewer goes mid-drag with Ctrl held.
        drop(session);
        serving.await.unwrap();
        let applied = probe.desk.input.lock().unwrap().clone();
        assert_eq!(
            applied[2..],
            [
                InputEvent::Key {
                    scan: 0x1D,
                    extended: false,
                    down: false
                },
                InputEvent::Mouse {
                    x: 100,
                    y: 200,
                    button: Some(MouseButton::Left),
                    down: false
                },
            ],
            "{applied:?}"
        );
    }

    #[tokio::test]
    async fn turning_take_over_off_lets_go_of_held_keys() {
        let (context, probe) = context(Some(ConsentAnswer::Once), true);
        let laptop = Identity::from_seed([68; 32]);
        let (mut session, _serving) = viewer(&context, &laptop, "laptop").await;
        assert!(matches!(session.recv().await, Ok(Message::Hello { .. })));
        arm(&mut session).await;
        session.send(&key(0x2A, false, true)).await.unwrap();
        until("Shift reached Windows", || {
            probe.desk.input.lock().unwrap().len() == 1
        })
        .await;
        probe.settings.send_modify(|s| s.take_over = false);
        until("Shift was let go", || {
            probe.desk.input.lock().unwrap().len() == 2
        })
        .await;
        assert_eq!(
            probe.desk.input.lock().unwrap()[1],
            InputEvent::Key {
                scan: 0x2A,
                extended: false,
                down: false
            }
        );
    }

    #[tokio::test]
    async fn a_question_is_withdrawn_when_the_viewer_leaves() {
        let (mut context, probe) = context(None, true);
        context.pace.consent = Duration::from_secs(30);
        let laptop = Identity::from_seed([69; 32]);
        let (session, serving) = viewer(&context, &laptop, "laptop").await;
        until("the owner is asked", || {
            !probe.waiting.lock().unwrap().is_empty()
        })
        .await;
        drop(session);
        // The host stops waiting at once and lets go of the question, so the window that
        // shows it can take it down.
        tokio::time::timeout(Duration::from_secs(2), serving)
            .await
            .expect("the host stopped waiting for the answer")
            .unwrap();
        assert!(probe.waiting.lock().unwrap()[0].is_closed());
        assert!(
            !probe
                .events
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, HostEvent::Started { .. }))
        );
    }

    #[tokio::test]
    async fn a_denied_pc_is_not_asked_again_for_a_while() {
        let (context, probe) = context(Some(ConsentAnswer::Deny), true);
        let sessions = Sessions::default();
        let laptop = Identity::from_seed([70; 32]);
        for _ in 0..2 {
            let (mut session, serving) =
                viewer_with(&context, &laptop, "laptop", sessions.clone()).await;
            assert_eq!(
                session.recv().await.unwrap(),
                Message::Bye {
                    reason: DENIED.into()
                }
            );
            serving.await.unwrap();
        }
        assert_eq!(
            probe.asked.lock().unwrap().len(),
            1,
            "the second time it is refused without a question"
        );
    }

    #[tokio::test]
    async fn a_pc_that_leaves_during_its_question_is_not_asked_again_for_a_while() {
        // Hanging up before the answer is no way round the wait after a Deny (R4).
        let (mut context, probe) = context(None, true);
        context.pace.consent = Duration::from_secs(30);
        let sessions = Sessions::default();
        let laptop = Identity::from_seed([79; 32]);
        let (session, serving) = viewer_with(&context, &laptop, "laptop", sessions.clone()).await;
        until("the owner is asked", || {
            !probe.waiting.lock().unwrap().is_empty()
        })
        .await;
        drop(session);
        serving.await.unwrap();
        let (mut session, serving) = viewer_with(&context, &laptop, "laptop", sessions).await;
        let answer = tokio::time::timeout(Duration::from_secs(2), session.recv()).await;
        assert_eq!(
            answer.expect("refused at once").unwrap(),
            Message::Bye {
                reason: DENIED.into()
            }
        );
        serving.await.unwrap();
        assert_eq!(probe.asked.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn only_a_few_questions_are_asked_a_minute() {
        // A new key each time is no way round it either: a few questions a minute in all,
        // so pinned PCs aren't kept out and Files isn't pulled to the front again and again.
        let (mut context, probe) = context(Some(ConsentAnswer::Deny), true);
        context.pace.questions_a_minute = 2;
        let sessions = Sessions::default();
        for seed in 0..3u8 {
            let stranger = Identity::from_seed([130 + seed; 32]);
            let (mut session, serving) =
                viewer_with(&context, &stranger, "stranger", sessions.clone()).await;
            let expected = if seed < 2 { DENIED } else { ASKED_TOO_OFTEN };
            assert_eq!(
                session.recv().await.unwrap(),
                Message::Bye {
                    reason: expected.into()
                }
            );
            serving.await.unwrap();
        }
        assert_eq!(probe.asked.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn one_address_gets_only_its_share_of_the_questions() {
        let (mut context, probe) = context(Some(ConsentAnswer::Deny), true);
        context.pace.questions_a_minute_from_one_address = 1;
        let sessions = Sessions::default();
        let tries = [
            ("192.168.1.50", DENIED),
            ("192.168.1.50", ASKED_TOO_OFTEN),
            ("192.168.1.51", DENIED),
        ];
        for (n, (from, expected)) in tries.into_iter().enumerate() {
            let stranger = Identity::from_seed([140 + n as u8; 32]);
            let from = Some(from.parse().unwrap());
            let (mut session, serving) =
                viewer_from(&context, &stranger, "stranger", sessions.clone(), from).await;
            assert_eq!(
                session.recv().await.unwrap(),
                Message::Bye {
                    reason: expected.into()
                }
            );
            serving.await.unwrap();
        }
        assert_eq!(probe.asked.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn a_pc_waiting_for_its_answer_cant_send_much() {
        // Until it is let in, a PC sends nothing over 4 KiB, as with its hello (R10).
        let (mut context, probe) = context(None, true);
        context.pace.consent = Duration::from_secs(30);
        let laptop = Identity::from_seed([82; 32]);
        let (mut session, serving) = viewer(&context, &laptop, "laptop").await;
        until("the owner is asked", || {
            !probe.waiting.lock().unwrap().is_empty()
        })
        .await;
        session
            .send(&Message::Clipboard {
                text: "x".repeat(100_000),
            })
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(2), serving)
            .await
            .expect("the host hung up")
            .unwrap();
        assert!(
            probe.waiting.lock().unwrap()[0].is_closed(),
            "the question went"
        );
    }

    #[tokio::test]
    async fn a_panic_as_the_session_starts_still_says_it_ended() {
        // The app's Started handler shows the banner and blanks this PC: when it breaks,
        // Ended must still come, or both would stay up with no session (R6).
        let (mut context, probe) = context(Some(ConsentAnswer::Once), true);
        let heard = Arc::clone(&probe.events);
        context.events = Arc::new(move |event| {
            let starting = matches!(event, HostEvent::Started { .. });
            heard.lock().unwrap().push(event);
            assert!(!starting, "the Started handler broke");
            Ok(())
        });
        let laptop = Identity::from_seed([83; 32]);
        let (_session, serving) = viewer(&context, &laptop, "laptop").await;
        assert!(serving.await.is_err(), "the session's task panicked");
        assert!(
            probe
                .events
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, HostEvent::Ended { .. }))
        );
    }

    #[tokio::test]
    async fn two_hosts_never_number_a_session_alike() {
        // A late Ended from a host just stopped must never end the next host's session.
        let (context, probe) = context(Some(ConsentAnswer::Once), true);
        for seed in 0..2u8 {
            let host = Host::start(
                Arc::new(Identity::from_seed([150 + seed; 32])),
                HostConfig {
                    lan: Some("127.0.0.1:0".parse().unwrap()),
                    relay: None,
                    relay_pace: RelayPace::default(),
                },
                context.clone(),
            )
            .await
            .unwrap();
            let address = host.lan_address().unwrap().to_string();
            let frames = crate::dial_lan(&address).await.unwrap();
            let laptop = Identity::from_seed([160 + seed; 32]);
            let mut session = handshake_initiator(frames, &laptop).await.unwrap();
            let hello = Message::Hello {
                name: "laptop".into(),
                screens: vec![],
            };
            session.send(&hello).await.unwrap();
            assert!(matches!(session.recv().await, Ok(Message::Hello { .. })));
            host.stop().await;
        }
        let started: Vec<u64> = probe
            .events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                HostEvent::Started { session, .. } => Some(*session),
                _ => None,
            })
            .collect();
        assert_eq!(started.len(), 2);
        assert_ne!(started[0], started[1], "{started:?}");
    }

    #[tokio::test]
    async fn an_aborted_session_still_says_it_ended() {
        // As Host::stop does when a session doesn't say goodbye in time.
        let (context, probe) = context(Some(ConsentAnswer::Once), true);
        let laptop = Identity::from_seed([71; 32]);
        let (mut session, serving) = viewer(&context, &laptop, "laptop").await;
        assert!(matches!(session.recv().await, Ok(Message::Hello { .. })));
        serving.abort();
        let _ = serving.await;
        until("Ended was heard", || {
            probe
                .events
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, HostEvent::Ended { .. }))
        })
        .await;
    }

    /// The reason the session ended, once it has: Ended's.
    async fn ended_reason(probe: &Probe, within: Duration) -> String {
        let deadline = Instant::now() + within;
        loop {
            let reason = probe.events.lock().unwrap().iter().find_map(|e| match e {
                HostEvent::Ended { reason, .. } => Some(reason.clone()),
                _ => None,
            });
            if let Some(reason) = reason {
                return reason;
            }
            assert!(Instant::now() < deadline, "the session never ended");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    #[tokio::test]
    async fn a_viewer_that_stops_reading_is_let_go_within_the_deadline() {
        // The viewer's lid closed: its connection stays up but nothing is read, so the
        // host's frames back up. The session ends, and with it banner, blank and block.
        let (mut context, probe) = context(Some(ConsentAnswer::Once), true);
        context.pace.send_within = Duration::from_millis(500);
        let laptop = Identity::from_seed([73; 32]);
        let (mut session, _serving) = viewer(&context, &laptop, "laptop").await;
        assert!(matches!(session.recv().await, Ok(Message::Hello { .. })));
        assert_eq!(
            ended_reason(&probe, Duration::from_secs(6)).await,
            STOPPED_ANSWERING
        );
        drop(session);
    }

    #[tokio::test]
    async fn a_viewer_that_stops_answering_stats_is_let_go() {
        // It reads, so nothing backs up, but it never answers: it is gone all the same.
        let (mut context, probe) = context(Some(ConsentAnswer::Once), true);
        context.pace.answer_within = Duration::from_millis(600);
        let laptop = Identity::from_seed([74; 32]);
        let (mut session, _serving) = viewer(&context, &laptop, "laptop").await;
        let reading = tokio::spawn(async move { while session.recv().await.is_ok() {} });
        assert_eq!(
            ended_reason(&probe, Duration::from_secs(3)).await,
            STOPPED_ANSWERING
        );
        reading.abort();
    }

    #[tokio::test]
    async fn a_session_whose_banner_cant_show_is_refused() {
        // The person at this PC must see who views it: no banner, no session.
        let (mut context, probe) = context(Some(ConsentAnswer::Once), true);
        let heard = Arc::clone(&probe.events);
        context.events = Arc::new(move |event| {
            let refused = matches!(event, HostEvent::Started { .. });
            heard.lock().unwrap().push(event);
            if refused {
                Err("This PC couldn't show that it is being viewed.".into())
            } else {
                Ok(())
            }
        });
        let laptop = Identity::from_seed([75; 32]);
        let (mut session, serving) = viewer(&context, &laptop, "laptop").await;
        assert_eq!(
            session.recv().await.unwrap(),
            Message::Bye {
                reason: "This PC couldn't show that it is being viewed.".into()
            },
            "nothing streamed"
        );
        serving.await.unwrap();
        assert!(
            probe
                .events
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, HostEvent::Ended { .. })),
            "the app hears the end"
        );
    }

    #[tokio::test]
    async fn forgetting_the_viewing_pc_ends_its_session() {
        let (context, _probe) = context(Some(ConsentAnswer::Once), true);
        let sessions = Sessions::default();
        let laptop = Identity::from_seed([76; 32]);
        let (mut session, serving) =
            viewer_with(&context, &laptop, "laptop", sessions.clone()).await;
        assert!(matches!(session.recv().await, Ok(Message::Hello { .. })));
        // Another PC forgotten: this session goes on.
        sessions.end_peer(&Identity::from_seed([77; 32]).public_key());
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(sessions.is_busy());
        sessions.end_peer(&laptop.public_key());
        assert_eq!(
            next_word(&mut session).await.unwrap(),
            Message::Bye {
                reason: ENDED.into()
            }
        );
        serving.await.unwrap();
    }

    #[tokio::test]
    async fn disconnect_ends_a_blocked_session() {
        let (context, _probe) = context(Some(ConsentAnswer::Once), true);
        let sessions = Sessions::default();
        let laptop = Identity::from_seed([72; 32]);
        let (mut session, serving) =
            viewer_with(&context, &laptop, "laptop", sessions.clone()).await;
        assert!(matches!(session.recv().await, Ok(Message::Hello { .. })));
        // The viewer stops reading but stays connected: the host's frames back up until it
        // waits on the network.
        tokio::time::sleep(Duration::from_secs(3)).await;
        sessions.end_all();
        tokio::time::timeout(Duration::from_secs(2), serving)
            .await
            .expect("Disconnect ended it")
            .unwrap();
        drop(session);
    }

    /// The next message that isn't video, stats or access.
    async fn next_word(session: &mut NoiseSession) -> Result<Message, LinkError> {
        loop {
            match session.recv().await {
                Ok(Message::Video { .. } | Message::Stats(_) | Message::Access { .. }) => {}
                other => return other,
            }
        }
    }

    async fn until(what: &str, mut ready: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !ready() {
            assert!(Instant::now() < deadline, "never happened: {what}");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    fn key(scan: u16, extended: bool, down: bool) -> Message {
        Message::Input(InputEvent::Key {
            scan,
            extended,
            down,
        })
    }

    #[tokio::test]
    async fn unknown_peer_needs_consent() {
        // Review Focus 2: an unknown PC is asked about; Deny ends the session and leaves
        // nothing behind.
        let (context, probe) = context(Some(ConsentAnswer::Deny), true);
        let laptop = Identity::from_seed([51; 32]);
        let (mut session, serving) = viewer(&context, &laptop, "laptop").await;
        let Ok(Message::Bye { reason }) = session.recv().await else {
            panic!("the first answer is bye");
        };
        assert_eq!(reason, DENIED);
        assert_eq!(session.recv().await, Err(LinkError::Closed));
        serving.await.unwrap();
        let asked = probe.asked.lock().unwrap();
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].name, "laptop");
        assert_eq!(asked[0].fingerprint, laptop.fingerprint());
        assert!(
            probe.book.0.lock().unwrap().list().is_empty(),
            "nothing pinned"
        );
        assert!(probe.desk.input.lock().unwrap().is_empty());
        assert!(
            !probe
                .events
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, HostEvent::Started { .. })),
            "no session started"
        );
    }

    #[tokio::test]
    async fn an_unanswered_question_is_a_deny() {
        let (context, probe) = context(None, true);
        let laptop = Identity::from_seed([56; 32]);
        let (mut session, serving) = viewer(&context, &laptop, "laptop").await;
        assert!(matches!(session.recv().await, Ok(Message::Bye { .. })));
        serving.await.unwrap();
        assert!(probe.book.0.lock().unwrap().list().is_empty());
    }

    #[tokio::test]
    async fn always_pins_the_peer() {
        let (context, probe) = context(Some(ConsentAnswer::Always), true);
        let laptop = Identity::from_seed([52; 32]);
        let (mut session, _serving) = viewer(&context, &laptop, "laptop").await;
        let Ok(Message::Hello { name, screens }) = session.recv().await else {
            panic!("the host says hello");
        };
        assert_eq!(name, "office-pc");
        assert_eq!(
            screens,
            [Screen {
                width: 640,
                height: 360
            }]
        );
        {
            let book = probe.book.0.lock().unwrap();
            let pinned = book.find(&laptop.public_key()).expect("pinned");
            assert_eq!(pinned.allowed, Allowed::Always);
            assert_eq!(pinned.name, "laptop");
        }
        // The first video is a key frame.
        let first = loop {
            if let Message::Video { keyframe, .. } = session.recv().await.unwrap() {
                break keyframe;
            }
        };
        assert!(first);
        drop(session);
        // Next time it isn't asked.
        let (mut again, _serving) = viewer(&context, &laptop, "laptop").await;
        assert!(matches!(again.recv().await, Ok(Message::Hello { .. })));
        assert_eq!(probe.asked.lock().unwrap().len(), 1, "asked once");
    }

    #[tokio::test]
    async fn refused_combos_send_a_reason() {
        let (context, probe) = context(Some(ConsentAnswer::Once), true);
        let laptop = Identity::from_seed([53; 32]);
        let (mut session, _serving) = viewer(&context, &laptop, "laptop").await;
        assert!(matches!(session.recv().await, Ok(Message::Hello { .. })));
        arm(&mut session).await;
        // Win+L: Win goes through, L is refused and the viewer hears why.
        session.send(&key(0x5B, true, true)).await.unwrap();
        session.send(&key(0x26, false, true)).await.unwrap();
        assert_eq!(
            next_word(&mut session).await.unwrap(),
            Message::Notice {
                text: crate::input::REFUSED.into()
            }
        );
        // Win+R goes through.
        session.send(&key(0x13, false, true)).await.unwrap();
        until("Win and R reached Windows", || {
            probe.desk.input.lock().unwrap().len() == 2
        })
        .await;
        let InputEvent::Key { scan, .. } = probe.desk.input.lock().unwrap()[1] else {
            panic!()
        };
        assert_eq!(scan, 0x13, "L never reached Windows");
        session.send(&key(0x13, false, false)).await.unwrap();
        session.send(&key(0x5B, true, false)).await.unwrap();
        // Ctrl+Alt+Del likewise.
        for (scan, extended) in [(0x1D, false), (0x38, false), (0x53, true)] {
            session.send(&key(scan, extended, true)).await.unwrap();
        }
        assert_eq!(
            next_word(&mut session).await.unwrap(),
            Message::Notice {
                text: crate::input::REFUSED.into()
            }
        );
        until("Ctrl and Alt reached Windows", || {
            probe.desk.input.lock().unwrap().len() == 6
        })
        .await;
        assert!(
            !probe
                .desk
                .input
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, InputEvent::Key { scan: 0x53, .. })),
            "Del never reached Windows"
        );
    }

    #[tokio::test]
    async fn a_blanked_host_tells_the_viewer() {
        let (context, probe) = context(Some(ConsentAnswer::Once), true);
        probe.settings.send_modify(|s| s.blank = true);
        let laptop = Identity::from_seed([61; 32]);
        let (mut session, _serving) = viewer(&context, &laptop, "laptop").await;
        assert!(matches!(session.recv().await, Ok(Message::Hello { .. })));
        assert_eq!(
            next_word(&mut session).await.unwrap(),
            Message::Blank { on: true }
        );
        // The owner turns blanking off meanwhile: the viewer hears that too.
        probe.settings.send_modify(|s| s.blank = false);
        assert_eq!(
            next_word(&mut session).await.unwrap(),
            Message::Blank { on: false }
        );
    }

    #[tokio::test]
    async fn view_only_drops_input() {
        let (context, probe) = context(Some(ConsentAnswer::Once), false);
        let laptop = Identity::from_seed([54; 32]);
        let (mut session, serving) = viewer(&context, &laptop, "laptop").await;
        assert!(matches!(session.recv().await, Ok(Message::Hello { .. })));
        assert_eq!(
            next_word(&mut session).await.unwrap(),
            Message::Notice {
                text: VIEW_ONLY.into()
            }
        );
        arm(&mut session).await;
        session.send(&key(0x1E, false, true)).await.unwrap();
        session
            .send(&Message::Clipboard {
                text: "secret".into(),
            })
            .await
            .unwrap();
        // The host reads messages in order: once it has heard these stats, it has read the
        // key and the clipboard before them.
        let marker = Stats {
            decode_ms: 7.0,
            ..Stats::default()
        };
        session.send(&Message::Stats(marker)).await.unwrap();
        until("the host read what came before the stats", || {
            probe
                .events
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, HostEvent::Stats { stats, .. } if stats.decode_ms == 7.0))
        })
        .await;
        // The owner lets it drive: the viewer hears so, and input goes through.
        probe.settings.send_modify(|s| s.take_over = true);
        assert_eq!(
            next_word(&mut session).await.unwrap(),
            Message::Notice {
                text: TAKE_OVER.into()
            }
        );
        session.send(&key(0x30, false, true)).await.unwrap();
        session
            .send(&Message::Bye {
                reason: "done".into(),
            })
            .await
            .unwrap();
        serving.await.unwrap();
        let applied = probe.desk.input.lock().unwrap().clone();
        assert_eq!(
            applied,
            [
                InputEvent::Key {
                    scan: 0x30,
                    extended: false,
                    down: true
                },
                // Still held when the viewer left: let go.
                InputEvent::Key {
                    scan: 0x30,
                    extended: false,
                    down: false
                }
            ],
            "only what came after take over was turned on"
        );
        assert!(probe.desk.clipboard.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn video_and_stats_reach_the_viewer() {
        let (context, probe) = context(Some(ConsentAnswer::Once), true);
        let laptop = Identity::from_seed([57; 32]);
        let (mut session, _serving) = viewer(&context, &laptop, "laptop").await;
        assert!(matches!(session.recv().await, Ok(Message::Hello { .. })));
        let mut units = Vec::new();
        let mut answered = false;
        let deadline = Instant::now() + Duration::from_secs(5);
        let measured = loop {
            assert!(Instant::now() < deadline, "no round trip came back");
            match session.recv().await.unwrap() {
                Message::Video { au, .. } => units.push(au[5]),
                Message::Stats(stats) if answered => break stats,
                Message::Stats(_) => {
                    // The viewer answers at once; the host times it.
                    let mine = Stats {
                        decode_ms: 2.5,
                        ..Stats::default()
                    };
                    session.send(&Message::Stats(mine)).await.unwrap();
                    answered = true;
                }
                _ => {}
            }
        };
        assert!(units.len() >= 3, "{units:?}");
        assert!(
            units.windows(2).all(|w| w[1] > w[0]),
            "in order, none twice: {units:?}"
        );
        assert!(measured.rtt_ms < 1_000, "{measured:?}");
        assert!(measured.fps > 0 && measured.kbps < 1_000, "{measured:?}");
        until("the window hears the viewer's numbers", || {
            probe
                .events
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, HostEvent::Stats { stats, .. } if stats.decode_ms == 2.5))
        })
        .await;
    }

    #[tokio::test]
    async fn a_second_viewer_meanwhile_hears_busy() {
        // On the LAN, as a real host listens (127.0.0.1 port 0 here).
        let (context, _probe) = context(Some(ConsentAnswer::Once), true);
        let host = Host::start(
            Arc::new(Identity::from_seed([58; 32])),
            HostConfig {
                lan: Some("127.0.0.1:0".parse().unwrap()),
                relay: None,
                relay_pace: RelayPace::default(),
            },
            context,
        )
        .await
        .unwrap();
        let address = host.lan_address().unwrap().to_string();
        let dial = |seed: u8, name: &'static str| {
            let address = address.clone();
            async move {
                let me = Identity::from_seed([seed; 32]);
                let frames = crate::dial_lan(&address).await.unwrap();
                let mut session = handshake_initiator(frames, &me).await.unwrap();
                let hello = Message::Hello {
                    name: name.into(),
                    screens: vec![],
                };
                session.send(&hello).await.unwrap();
                session
            }
        };
        let mut first = dial(59, "laptop").await;
        assert!(matches!(first.recv().await, Ok(Message::Hello { .. })));
        let mut second = dial(60, "tablet").await;
        assert_eq!(
            second.recv().await,
            Ok(Message::Bye {
                reason: BUSY.into()
            })
        );
        // Server mode off: the first hears the session end.
        host.stop().await;
        assert_eq!(
            next_word(&mut first).await,
            Ok(Message::Bye {
                reason: ENDED.into()
            })
        );
    }
}
