//! The host (DESIGN FR-17, 7.9, 11): one session from the viewer's hello to its end. An
//! unknown PC gets the question "<name> (<fingerprint>) wants to see and drive this PC.
//! Allow once / Always / Deny."; Deny leaves nothing behind and Always pins it. Then the
//! screen streams as H.264 and, while take over is on, the viewer's keyboard and mouse
//! drive this PC (Win+L and Ctrl+Alt+Del refused, with the reason). Everything that
//! touches the real desktop comes through `HostDesk`, so tests run whole sessions with
//! fakes.

use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::MissedTickBehavior;

use crate::LinkError;
use crate::codec::{Message, Screen, Stats};
use crate::identity::{Identity, fingerprint_of};
use crate::input::{ComboGuard, InputSink};
use crate::noise::{NoiseSession, handshake_responder};
use crate::peers::{Allowed, Peer};
use crate::relay_client::{RelayHost, RelayStatus};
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
const GONE: &str = "The viewer went away.";
/// A name longer than this is cut; a clipboard text longer than this is ignored.
const LONGEST_NAME: usize = 64;
const LONGEST_CLIPBOARD: usize = 1024 * 1024;
/// A viewer that hasn't said hello by then is let go.
const HELLO_WITHIN: Duration = Duration::from_secs(10);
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

/// The session's timings.
#[derive(Debug, Clone, Copy)]
pub struct Pace {
    /// A frame is asked for this often (30 a second).
    pub frame: Duration,
    /// Stats go this often.
    pub stats: Duration,
    /// The consent question waits this long, then counts as Deny.
    pub consent: Duration,
}

impl Default for Pace {
    fn default() -> Self {
        Pace {
            frame: Duration::from_millis(33),
            stats: Duration::from_secs(1),
            consent: Duration::from_secs(60),
        }
    }
}

/// Asks the person at this PC the consent question; the answer comes on the receiver.
pub type AskConsent = Arc<dyn Fn(ConsentRequest) -> oneshot::Receiver<ConsentAnswer> + Send + Sync>;
/// Hears each session's events.
pub type HostEvents = Arc<dyn Fn(HostEvent) + Send + Sync>;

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

/// The sessions of one host: one at a time (its question included), and a way to end
/// them all.
#[derive(Clone)]
pub struct Sessions {
    held: Arc<Mutex<Option<u64>>>,
    ended: Arc<watch::Sender<u64>>,
}

impl Default for Sessions {
    fn default() -> Self {
        Sessions {
            held: Arc::new(Mutex::new(None)),
            ended: Arc::new(watch::Sender::new(0)),
        }
    }
}

impl Sessions {
    fn take(&self, session: u64) -> bool {
        let mut held = lock(&self.held);
        if held.is_some() {
            return false;
        }
        *held = Some(session);
        true
    }

    fn free(&self, session: u64) {
        let mut held = lock(&self.held);
        if *held == Some(session) {
            *held = None;
        }
    }

    /// Whether a session (or its question) is under way.
    pub fn is_busy(&self) -> bool {
        lock(&self.held).is_some()
    }

    /// Ends every session now: each says goodbye to its viewer.
    pub fn end_all(&self) {
        self.ended.send_modify(|n| *n = n.wrapping_add(1));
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

/// A name another PC gave, made safe to show: no control characters, at most 64 of them.
fn clean_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| !c.is_control())
        .take(LONGEST_NAME)
        .collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        "A PC with no name".to_owned()
    } else {
        cleaned.to_owned()
    }
}

/// Serves one viewer's connection to its end.
pub async fn serve_session(
    frames: Frames,
    me: Arc<Identity>,
    context: HostContext,
    id: u64,
    sessions: Sessions,
) {
    let mut ended = sessions.ended.subscribe();
    let Ok(mut session) = handshake_responder(frames, &me).await else {
        return;
    };
    let name = match tokio::time::timeout(HELLO_WITHIN, session.recv()).await {
        Ok(Ok(Message::Hello { name, .. })) => clean_name(&name),
        _ => {
            session.close();
            return;
        }
    };
    if !sessions.take(id) {
        let _ = session
            .send(&Message::Bye {
                reason: BUSY.into(),
            })
            .await;
        session.close();
        return;
    }
    run(&mut session, &name, &context, id, &mut ended).await;
    session.close();
    sessions.free(id);
}

/// The consent question (unless the viewer is pinned), then the stream.
async fn run(
    session: &mut NoiseSession,
    name: &str,
    context: &HostContext,
    id: u64,
    ended: &mut watch::Receiver<u64>,
) {
    let viewer = session.remote_public_key();
    let fingerprint = fingerprint_of(&viewer);
    if context.peers.allows(&viewer) {
        context.peers.seen(&viewer);
    } else {
        let asked = (context.ask)(ConsentRequest {
            name: name.to_owned(),
            fingerprint: fingerprint.clone(),
            public_key: viewer,
        });
        let answer = tokio::select! {
            answer = tokio::time::timeout(context.pace.consent, asked) => match answer {
                Ok(Ok(answer)) => answer,
                // Not answered in time, or the question went away: no.
                _ => ConsentAnswer::Deny,
            },
            () = told_to_end(ended) => ConsentAnswer::Deny,
        };
        match answer {
            ConsentAnswer::Deny => {
                let _ = session
                    .send(&Message::Bye {
                        reason: DENIED.into(),
                    })
                    .await;
                return;
            }
            ConsentAnswer::Always => {
                context
                    .peers
                    .pin(Peer::new(viewer, name, Allowed::Always, Some(now_ms())));
            }
            ConsentAnswer::Once => {}
        }
    }
    (context.events)(HostEvent::Started {
        session: id,
        name: name.to_owned(),
        fingerprint,
    });
    let reason = stream(session, context, id, ended).await;
    (context.events)(HostEvent::Ended {
        session: id,
        reason,
    });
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

/// The stream: video out, input in, stats both ways, until either side ends it. Its end
/// in words.
async fn stream(
    session: &mut NoiseSession,
    context: &HostContext,
    id: u64,
    ended: &mut watch::Receiver<u64>,
) -> String {
    let (mut encoder, screen, mut input) = match Encoder::start(Arc::clone(&context.desk)).await {
        Ok(started) => started,
        Err(e) => {
            let reason = format!("This PC couldn't show its screen: {e}");
            let _ = session
                .send(&Message::Bye {
                    reason: reason.clone(),
                })
                .await;
            return reason;
        }
    };
    let mut settings = context.settings.clone();
    let (host_name, mut take_over, mut blank) = {
        let now = settings.borrow_and_update();
        (now.name.clone(), now.take_over, now.blank)
    };
    let hello = Message::Hello {
        name: host_name,
        screens: vec![screen],
    };
    if session.send(&hello).await.is_err() {
        return GONE.into();
    }
    if !take_over
        && session
            .send(&Message::Notice {
                text: VIEW_ONLY.into(),
            })
            .await
            .is_err()
    {
        return GONE.into();
    }
    if blank && session.send(&Message::Blank { on: true }).await.is_err() {
        return GONE.into();
    }
    let mut frame_tick = tokio::time::interval(context.pace.frame);
    frame_tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let stats_every = context.pace.stats;
    let mut stats_tick =
        tokio::time::interval_at(tokio::time::Instant::now() + stats_every, stats_every);
    // The first frame is a key frame.
    let mut waiting = encoder.ask(true, None);
    let mut guard = ComboGuard::default();
    let mut bitrate = BitrateControl::default();
    let mut new_bitrate = None;
    let mut stats_sent: Option<Instant> = None;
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
                        let video = Message::Video {
                            screen: 0,
                            ts: unit.ts_us,
                            keyframe: unit.keyframe,
                            au: unit.au,
                        };
                        if session.send(&video).await.is_err() {
                            return GONE.into();
                        }
                    }
                    Some(Ok(None)) => {}
                    Some(Err(e)) => {
                        let reason = format!("This PC's screen stopped: {e}");
                        let _ = session.send(&Message::Bye { reason: reason.clone() }).await;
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
                let seconds = stats_every.as_secs_f32().max(0.001);
                last.fps = (frames as f32 / seconds).round() as u32;
                last.kbps = (bytes as f32 * 8.0 / 1000.0 / seconds).round() as u32;
                (frames, bytes) = (0, 0);
                if session.send(&Message::Stats(last)).await.is_err() {
                    return GONE.into();
                }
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
                        let text = if take_over { TAKE_OVER } else { VIEW_ONLY };
                        if session.send(&Message::Notice { text: text.into() }).await.is_err() {
                            return GONE.into();
                        }
                    }
                    if now_blank != blank {
                        blank = now_blank;
                        if session.send(&Message::Blank { on: blank }).await.is_err() {
                            return GONE.into();
                        }
                    }
                }
            }
            () = told_to_end(ended) => {
                let _ = session.send(&Message::Bye { reason: ENDED.into() }).await;
                return ENDED.into();
            }
            message = session.recv() => match message {
                Ok(Message::Input(event)) => {
                    if !take_over {
                        continue;
                    }
                    match guard.check(&event) {
                        Ok(()) => {
                            // A refused injection (an admin window in front) is the
                            // viewer's to see on screen, not a reason to end.
                            let _ = input.apply(&event);
                        }
                        Err(reason) => {
                            let notice = Message::Notice { text: reason.into() };
                            if session.send(&notice).await.is_err() {
                                return GONE.into();
                            }
                        }
                    }
                }
                Ok(Message::Clipboard { text }) => {
                    if take_over && text.len() <= LONGEST_CLIPBOARD {
                        let _ = context.desk.set_clipboard(&text);
                    }
                }
                Ok(Message::Stats(theirs)) => {
                    if let Some(sent) = stats_sent.take() {
                        last.rtt_ms = u32::try_from(sent.elapsed().as_millis()).unwrap_or(u32::MAX);
                        if let Some(bps) = bitrate.on_round_trip(last.rtt_ms, Instant::now()) {
                            new_bitrate = Some(bps);
                        }
                    }
                    let both = Stats { decode_ms: theirs.decode_ms, ..last };
                    (context.events)(HostEvent::Stats { session: id, stats: both });
                }
                Ok(Message::Bye { .. }) => return "The viewer ended the session.".into(),
                // Hello again, video, blank: not the viewer's to send.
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
        let next_id = Arc::new(AtomicU64::new(1));
        let mut tasks = Vec::new();
        let mut lan_address = None;
        if let Some(address) = config.lan {
            let mut listener = LanListener::bind(address).await?;
            lan_address = Some(listener.local_addr()?);
            let (me, context, sessions, next_id) = (
                Arc::clone(&me),
                context.clone(),
                sessions.clone(),
                Arc::clone(&next_id),
            );
            tasks.push(tokio::spawn(async move {
                let mut running = JoinSet::new();
                loop {
                    tokio::select! {
                        accepted = listener.accept() => {
                            let Ok((frames, _from)) = accepted else { break };
                            let id = next_id.fetch_add(1, Ordering::SeqCst);
                            running.spawn(serve_session(frames, Arc::clone(&me), context.clone(), id, sessions.clone()));
                        }
                        Some(_) = running.join_next(), if !running.is_empty() => {}
                    }
                }
            }));
        }
        let (mut relay_status, mut relay_online) = (None, None);
        if let Some((url, tls)) = config.relay {
            let mut relay = RelayHost::start(url, Arc::clone(&me), tls);
            relay_status = Some(relay.watch_status());
            relay_online = Some(relay.watch_online());
            let (me, context, sessions, next_id) = (
                Arc::clone(&me),
                context.clone(),
                sessions.clone(),
                Arc::clone(&next_id),
            );
            tasks.push(tokio::spawn(async move {
                let mut running = JoinSet::new();
                loop {
                    tokio::select! {
                        next = relay.next() => {
                            let Some((_from, frames)) = next else { break };
                            let id = next_id.fetch_add(1, Ordering::SeqCst);
                            running.spawn(serve_session(frames, Arc::clone(&me), context.clone(), id, sessions.clone()));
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

    /// Stops serving: running sessions say goodbye and end, then nothing more is taken.
    pub async fn stop(self) {
        self.sessions.end_all();
        let until = Instant::now() + GOODBYE_WITHIN;
        while self.sessions.is_busy() && Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        drop(self);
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
    use crate::{InputEvent, Peers, handshake_initiator};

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
        let unanswered = Arc::new(Mutex::new(Vec::new()));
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
            events: Arc::new(move |event| heard.lock().unwrap().push(event)),
            desk: Arc::new(desk.clone()),
            pace: Pace {
                frame: Duration::from_millis(20),
                stats: Duration::from_millis(150),
                consent: Duration::from_millis(300),
            },
        };
        let probe = Probe {
            book,
            desk,
            asked,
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
        let host = Arc::new(Identity::from_seed([50; 32]));
        let (near, far) = Frames::memory_pair();
        let serving = tokio::spawn(serve_session(
            far,
            host,
            context.clone(),
            1,
            Sessions::default(),
        ));
        let mut session = handshake_initiator(near, who).await.unwrap();
        let hello = Message::Hello {
            name: name.into(),
            screens: vec![],
        };
        session.send(&hello).await.unwrap();
        (session, serving)
    }

    /// The next message that isn't video or stats.
    async fn next_word(session: &mut NoiseSession) -> Result<Message, LinkError> {
        loop {
            match session.recv().await {
                Ok(Message::Video { .. } | Message::Stats(_)) => {}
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
            [InputEvent::Key {
                scan: 0x30,
                extended: false,
                down: true
            }],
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
