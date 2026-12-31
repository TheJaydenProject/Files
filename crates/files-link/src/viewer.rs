//! The viewer (DESIGN 7.9): it dials a host by id through the relay or by address on the
//! LAN, checks that the PC that answered is the one meant (its key gives the id dialled,
//! or is the key accepted the first time that address was opened; a first open says
//! nothing until the owner accepts the key), says hello, then passes the host's video,
//! notices and stats to the window and sends the window's keyboard, mouse and clipboard.
//! The window decodes the video itself (WebCodecs).

use std::future::Future;
use std::time::{Duration, Instant};

use tokio::sync::mpsc;
use tokio::time::timeout;

use crate::LinkError;
use crate::codec::{InputEvent, Message, Screen, Stats};
use crate::identity::{Identity, fingerprint_of, id_of, is_link_id};
use crate::noise::{NoiseSession, handshake_initiator};
use crate::relay_client::dial_relay;
use crate::text::{LONGEST_NOTICE, clean_name, clean_text};
use crate::transport::{Frames, TlsConfig, connect, dial_lan, lan_url};

/// The host's owner has 60 s to answer the consent question; a little more for the rest.
const HELLO_WITHIN: Duration = Duration::from_secs(75);
/// What the window says when the host went without a goodbye.
pub const CLOSED: &str = "The other PC closed the session.";
const YOU_CLOSED: &str = "You closed the session.";
/// The host sends stats each second: nothing at all for this long ends the session.
pub const QUIET_WITHIN: Duration = Duration::from_secs(10);
/// What the window says when the host went silent with the connection still up.
pub const WENT_QUIET: &str =
    "The other PC stopped answering: the network may have dropped, so the session ended.";
/// A first open ends here: nothing was said to the PC, whose key the owner checks first.
pub const NOT_TRUSTED_YET: &str = "Files said nothing to that PC yet: compare its fingerprint with the one Settings, Link shows on it.";
/// A pinned address answered with another key: nothing was said to it.
pub const KEY_CHANGED: &str = "The PC at that address holds a different key from the one accepted before, so Files said nothing to it.";

/// How the viewer knows the PC that answered is the one meant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostCheck {
    /// Its key must give this id (dialled by id, or as `id@address`).
    Id(String),
    /// Its key must be the one accepted the first time this address was opened.
    Pinned([u8; 32]),
    /// This address was never opened from this PC: nothing is said to whatever answers
    /// until the owner accepts the key it holds.
    FirstOpen,
}

/// What a viewer session goes by.
#[derive(Debug, Clone)]
pub struct ViewerSetup {
    /// This PC's name, which the host's owner is shown.
    pub name: String,
    pub check: HostCheck,
    /// Nothing from the host for this long ends the session.
    pub quiet: Duration,
}

impl ViewerSetup {
    pub fn new(name: &str, check: HostCheck) -> ViewerSetup {
        ViewerSetup {
            name: name.to_owned(),
            check,
            quiet: QUIET_WITHIN,
        }
    }
}

/// Where the viewer reaches the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// Through the relay, by the host's Link id.
    Relay { id: String },
    /// On the LAN; with the host's id when it was written `id@address`.
    Lan { address: String, id: Option<String> },
}

impl Target {
    /// The id the viewer means, which the host's key must give.
    pub fn expected_id(&self) -> Option<&str> {
        match self {
            Target::Relay { id } => Some(id),
            Target::Lan { id, .. } => id.as_deref(),
        }
    }

    /// The name a key accepted for this address is kept under: `host:port` in lower case.
    /// None for a target with an id, whose key is checked against the id instead.
    pub fn pin_name(&self) -> Option<String> {
        match self {
            Target::Lan { address, id: None } => {
                let url = lan_url(address).ok()?;
                Some(url.trim_start_matches("ws://").to_ascii_lowercase())
            }
            _ => None,
        }
    }

    /// How a session to this target checks the host, given the key accepted for its
    /// address before, if any.
    pub fn check(&self, pinned: Option<[u8; 32]>) -> HostCheck {
        match (self.expected_id(), pinned) {
            (Some(id), _) => HostCheck::Id(id.to_owned()),
            (None, Some(key)) => HostCheck::Pinned(key),
            (None, None) => HostCheck::FirstOpen,
        }
    }
}

fn is_id(text: &str) -> bool {
    is_link_id(text)
}

/// What the Id box takes: a Link id (16 letters and digits 2 to 7: through the relay),
/// `id@address` (on the LAN, checked), or an address (on the LAN).
pub fn parse_target(text: &str) -> Result<Target, LinkError> {
    let text = text.trim();
    let wrong =
        || LinkError::Unreachable(format!("\"{text}\", which is neither an id nor an address"));
    if text.is_empty() || text.contains(char::is_whitespace) {
        return Err(wrong());
    }
    let lower = text.to_ascii_lowercase();
    if is_id(&lower) {
        return Ok(Target::Relay { id: lower });
    }
    if let Some((id, address)) = text.split_once('@') {
        let id = id.to_ascii_lowercase();
        if !is_id(&id) || address.is_empty() {
            return Err(wrong());
        }
        return Ok(Target::Lan {
            address: address.to_owned(),
            id: Some(id),
        });
    }
    Ok(Target::Lan {
        address: text.to_owned(),
        id: None,
    })
}

/// Dials `target`: through the relay for an id (`relay` and its TLS settings), else on
/// the LAN.
pub async fn dial_target(
    target: &Target,
    me: &Identity,
    relay: Option<(&str, Option<TlsConfig>)>,
) -> Result<Frames, LinkError> {
    match target {
        Target::Relay { id } => {
            let (url, tls) = relay.ok_or(LinkError::NoRelay)?;
            dial_relay(url, me, id, tls).await
        }
        Target::Lan { address, .. } => dial_lan(address).await,
    }
}

/// What the window hears.
#[derive(Debug, Clone, PartialEq)]
pub enum ViewerEvent {
    /// The host said hello: the name it gave (cleaned, but the host's own words), its
    /// fingerprint and id, its screen, and whether its key was checked against the id
    /// dialled (`by_id`) or against the key accepted for the address.
    Connected {
        name: String,
        fingerprint: String,
        id: String,
        screen: Option<Screen>,
        by_id: bool,
    },
    /// A first open: the key the PC at the address holds, for the owner to accept or not.
    /// Nothing was said to it.
    NewHost {
        fingerprint: String,
        id: String,
        public_key: [u8; 32],
    },
    /// The PC at a pinned address holds another key: both fingerprints. Nothing was said to
    /// it.
    KeyChanged {
        pinned: String,
        fingerprint: String,
        public_key: [u8; 32],
    },
    Video {
        ts: u64,
        keyframe: bool,
        au: Vec<u8>,
    },
    Notice {
        text: String,
    },
    /// The host's numbers.
    Stats(Stats),
    Blank {
        on: bool,
    },
}

/// What the window asks.
#[derive(Debug, Clone, PartialEq)]
pub enum ViewerCommand {
    Input(Vec<InputEvent>),
    /// Text for the host's clipboard (it takes it while it lets the viewer drive).
    Clipboard(String),
    /// The window's decoder: its time a frame and the frames it shows a second.
    Decoded {
        decode_ms: f32,
        fps: u32,
    },
    Close,
}

/// The window's decoder numbers heard so far: its time a frame, and frames shown a second.
type Decoded = (f32, u32);

/// `work`, unless the window closes first (or says Close): then None. The decoder's
/// numbers are kept in `decoded`; anything else the window sends before the host has said
/// hello means nothing yet.
async fn or_closed<T>(
    commands: &mut mpsc::Receiver<ViewerCommand>,
    decoded: &mut Decoded,
    work: impl Future<Output = T>,
) -> Option<T> {
    tokio::pin!(work);
    loop {
        tokio::select! {
            done = &mut work => return Some(done),
            command = commands.recv() => match command {
                Some(ViewerCommand::Close) | None => return None,
                Some(ViewerCommand::Decoded { decode_ms, fps }) => *decoded = (decode_ms, fps),
                Some(_) => {}
            },
        }
    }
}

/// Leaves a session at the window's word: a goodbye, then closed.
async fn leave(session: &mut NoiseSession) -> String {
    let goodbye = Message::Bye {
        reason: "The viewer closed the session.".into(),
    };
    let _ = timeout(Duration::from_secs(1), session.send(&goodbye)).await;
    session.close();
    YOU_CLOSED.into()
}

/// Dials `target` (through `relay` for an id) and runs a viewer session there, as
/// `run_viewer`; a window closed while dialling ends it at once.
pub async fn view_target(
    target: &Target,
    relay: Option<(&str, Option<TlsConfig>)>,
    me: &Identity,
    setup: ViewerSetup,
    events: impl Fn(ViewerEvent) + Send,
    mut commands: mpsc::Receiver<ViewerCommand>,
) -> String {
    let mut decoded = (0.0, 0);
    let Some(dialled) =
        or_closed(&mut commands, &mut decoded, dial_target(target, me, relay)).await
    else {
        return YOU_CLOSED.into();
    };
    match dialled {
        Ok(frames) => run_viewer(frames, me, setup, events, commands).await,
        Err(e) => e.to_string(),
    }
}

/// Runs a viewer session over `frames` until it ends: its end, in words. The host is
/// checked as `setup.check` says before anything is said to it; the window's closing ends
/// it at any point.
pub async fn run_viewer(
    frames: Frames,
    me: &Identity,
    setup: ViewerSetup,
    events: impl Fn(ViewerEvent) + Send,
    mut commands: mpsc::Receiver<ViewerCommand>,
) -> String {
    let mut decoded = (0.0, 0);
    let Some(shaken) =
        or_closed(&mut commands, &mut decoded, handshake_initiator(frames, me)).await
    else {
        return YOU_CLOSED.into();
    };
    let mut session = match shaken {
        Ok(session) => session,
        Err(e) => return e.to_string(),
    };
    let host_key = session.remote_public_key();
    let fingerprint = fingerprint_of(&host_key);
    match &setup.check {
        HostCheck::Id(id) if id_of(&host_key) != *id => {
            session.close();
            return format!(
                "The PC that answered isn't the PC with id {id}: its fingerprint is {fingerprint}."
            );
        }
        HostCheck::Pinned(key) if *key != host_key => {
            session.close();
            events(ViewerEvent::KeyChanged {
                pinned: fingerprint_of(key),
                fingerprint,
                public_key: host_key,
            });
            return KEY_CHANGED.into();
        }
        HostCheck::FirstOpen => {
            session.close();
            events(ViewerEvent::NewHost {
                fingerprint,
                id: id_of(&host_key),
                public_key: host_key,
            });
            return NOT_TRUSTED_YET.into();
        }
        _ => {}
    }
    let hello = Message::Hello {
        name: setup.name.clone(),
        screens: vec![],
    };
    if session.send(&hello).await.is_err() {
        return CLOSED.into();
    }
    let waited = or_closed(
        &mut commands,
        &mut decoded,
        timeout(HELLO_WITHIN, session.recv()),
    )
    .await;
    let Some(answer) = waited else {
        // The host's owner may be deciding: the goodbye withdraws the question.
        return leave(&mut session).await;
    };
    match answer {
        Ok(Ok(Message::Hello { name, screens })) => events(ViewerEvent::Connected {
            name: clean_name(&name),
            fingerprint,
            id: id_of(&host_key),
            screen: screens.first().copied(),
            by_id: matches!(setup.check, HostCheck::Id(_)),
        }),
        Ok(Ok(Message::Bye { reason })) => return clean_text(&reason, LONGEST_NOTICE),
        Ok(Ok(_)) => {
            session.close();
            return "The other PC broke the Link protocol: it said something before hello.".into();
        }
        Ok(Err(LinkError::Closed)) => return CLOSED.into(),
        Ok(Err(e)) => return e.to_string(),
        Err(_) => {
            session.close();
            return "The other PC didn't answer in time.".into();
        }
    }
    stream(&mut session, &events, &mut commands, setup.quiet, decoded).await
}

/// The session after hello: the host's messages to the window, the window's to the host,
/// until either ends it or the host goes quiet.
async fn stream(
    session: &mut NoiseSession,
    events: &(impl Fn(ViewerEvent) + Send),
    commands: &mut mpsc::Receiver<ViewerCommand>,
    quiet: Duration,
    decoded: Decoded,
) -> String {
    let (mut decode_ms, mut fps) = decoded;
    // The clipboard goes only while the host lets this viewer drive it.
    let mut take_over = false;
    let mut heard = Instant::now();
    let mut check = tokio::time::interval((quiet / 4).max(Duration::from_millis(10)));
    loop {
        tokio::select! {
            message = session.recv() => {
                heard = Instant::now();
                match message {
                    Ok(Message::Video { ts, keyframe, au, .. }) => {
                        events(ViewerEvent::Video { ts, keyframe, au });
                    }
                    Ok(Message::Notice { text }) => events(ViewerEvent::Notice {
                        text: clean_text(&text, LONGEST_NOTICE),
                    }),
                    Ok(Message::Stats(theirs)) => {
                        events(ViewerEvent::Stats(theirs));
                        // Answered at once: the host times the round trip by it.
                        let mine = Stats { decode_ms, fps, ..Stats::default() };
                        if session.send(&Message::Stats(mine)).await.is_err() {
                            return CLOSED.into();
                        }
                    }
                    Ok(Message::Blank { on }) => events(ViewerEvent::Blank { on }),
                    Ok(Message::Access { take_over: now }) => take_over = now,
                    Ok(Message::Bye { reason }) => return clean_text(&reason, LONGEST_NOTICE),
                    Ok(_) => {}
                    Err(LinkError::Closed) => return CLOSED.into(),
                    Err(e) => return e.to_string(),
                }
            }
            _ = check.tick() => {
                if heard.elapsed() > quiet {
                    session.close();
                    return WENT_QUIET.into();
                }
            }
            command = commands.recv() => match command {
                Some(ViewerCommand::Input(inputs)) => {
                    for input in inputs {
                        if session.send(&Message::Input(input)).await.is_err() {
                            return CLOSED.into();
                        }
                    }
                }
                Some(ViewerCommand::Clipboard(text)) => {
                    if take_over && session.send(&Message::Clipboard { text }).await.is_err() {
                        return CLOSED.into();
                    }
                }
                Some(ViewerCommand::Decoded { decode_ms: ms, fps: shown }) => {
                    (decode_ms, fps) = (ms, shown);
                }
                Some(ViewerCommand::Close) | None => return leave(session).await,
            },
        }
    }
}

/// A session's end as the window says it: one through the relay that ended without a
/// goodbye says "Link: relay unreachable" when the relay can't be reached now (DESIGN 10).
pub async fn explain_end(
    reason: String,
    target: &Target,
    relay: Option<(&str, Option<TlsConfig>)>,
) -> String {
    if reason != CLOSED {
        return reason;
    }
    let (Target::Relay { .. }, Some((url, tls))) = (target, relay) else {
        return reason;
    };
    match connect(url, tls).await {
        Ok(_) => reason,
        Err(_) => LinkError::RelayUnreachable.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use super::*;
    use crate::{Screen, Stats, handshake_responder};

    #[test]
    fn targets_read_as_ids_or_addresses() {
        assert_eq!(
            parse_target(" ABCDEFGHIJKLMNOP "),
            Ok(Target::Relay {
                id: "abcdefghijklmnop".into()
            })
        );
        assert_eq!(
            parse_target("abcdefghijklmnop@192.168.1.20"),
            Ok(Target::Lan {
                address: "192.168.1.20".into(),
                id: Some("abcdefghijklmnop".into())
            })
        );
        assert_eq!(
            parse_target("office-pc:5000"),
            Ok(Target::Lan {
                address: "office-pc:5000".into(),
                id: None
            })
        );
        // 0, 1, 8 and 9 aren't base32: a 16-character name is an address.
        assert!(matches!(
            parse_target("abcdefghijklmn01"),
            Ok(Target::Lan { id: None, .. })
        ));
        assert!(parse_target("").is_err());
        assert!(parse_target("two words").is_err());
        assert!(parse_target("notanid@").is_err());
    }

    /// The host's end for a viewer test: its identity, and its session once the viewer has
    /// shaken hands.
    async fn host_side(seed: u8, frames: Frames) -> (Identity, NoiseSession) {
        let host = Identity::from_seed([seed; 32]);
        let session = handshake_responder(frames, &host).await.unwrap();
        (host, session)
    }

    fn recorder() -> (
        Arc<Mutex<Vec<ViewerEvent>>>,
        impl Fn(ViewerEvent) + Send + 'static,
    ) {
        let heard = Arc::new(Mutex::new(Vec::new()));
        let keep = Arc::clone(&heard);
        (heard, move |event| keep.lock().unwrap().push(event))
    }

    #[tokio::test]
    async fn a_viewer_checks_the_host_against_the_id_it_dialled() {
        // A relay, or a LAN impostor, that hands the viewer another PC is caught.
        let me = Identity::from_seed([70; 32]);
        let meant = Identity::from_seed([71; 32]);
        let (near, far) = Frames::memory_pair();
        let (_commands_tx, commands) = mpsc::channel(8);
        let (heard, events) = recorder();
        let viewer = tokio::spawn(async move {
            let setup = ViewerSetup::new("laptop", HostCheck::Id(meant.id()));
            run_viewer(near, &me, setup, events, commands).await
        });
        let (_impostor, mut host) = host_side(72, far).await;
        let ended = viewer.await.unwrap();
        assert!(ended.contains("isn't the PC"), "{ended}");
        assert_eq!(
            host.recv().await,
            Err(LinkError::Closed),
            "no hello was sent"
        );
        assert!(heard.lock().unwrap().is_empty(), "nothing was shown");
    }

    #[tokio::test]
    async fn the_viewer_shows_the_host_and_answers_its_stats() {
        let me = Identity::from_seed([73; 32]);
        let (near, far) = Frames::memory_pair();
        let (commands_tx, commands) = mpsc::channel(8);
        let (heard, events) = recorder();
        let host_id = Identity::from_seed([74; 32]).id();
        let viewer = tokio::spawn(async move {
            let setup = ViewerSetup::new("laptop", HostCheck::Id(host_id));
            run_viewer(near, &me, setup, events, commands).await
        });
        let (host, mut session) = host_side(74, far).await;
        assert_eq!(
            session.recv().await.unwrap(),
            Message::Hello {
                name: "laptop".into(),
                screens: vec![]
            }
        );
        let screen = Screen {
            width: 1920,
            height: 1080,
        };
        session
            .send(&Message::Hello {
                name: "office-pc".into(),
                screens: vec![screen],
            })
            .await
            .unwrap();
        let video = Message::Video {
            screen: 0,
            ts: 5,
            keyframe: true,
            au: vec![0, 0, 0, 1, 0x65],
        };
        session.send(&video).await.unwrap();
        // The window's decoder reports, then the host's stats get the viewer's at once.
        commands_tx
            .send(ViewerCommand::Decoded {
                decode_ms: 3.5,
                fps: 29,
            })
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        let host_stats = Stats {
            rtt_ms: 12,
            fps: 30,
            kbps: 5_000,
            encode_ms: 4.0,
            decode_ms: 0.0,
        };
        session.send(&Message::Stats(host_stats)).await.unwrap();
        let Message::Stats(answer) = session.recv().await.unwrap() else {
            panic!("the viewer answers stats with stats");
        };
        assert_eq!((answer.decode_ms, answer.fps), (3.5, 29));
        commands_tx.send(ViewerCommand::Close).await.unwrap();
        assert!(matches!(session.recv().await.unwrap(), Message::Bye { .. }));
        viewer.await.unwrap();
        let heard = heard.lock().unwrap();
        assert_eq!(
            heard[0],
            ViewerEvent::Connected {
                name: "office-pc".into(),
                fingerprint: host.fingerprint(),
                id: host.id(),
                screen: Some(screen),
                by_id: true,
            }
        );
        assert!(heard.contains(&ViewerEvent::Video {
            ts: 5,
            keyframe: true,
            au: vec![0, 0, 0, 1, 0x65]
        }));
        assert!(heard.contains(&ViewerEvent::Stats(host_stats)));
    }

    #[tokio::test]
    async fn input_from_the_window_reaches_the_host_in_order() {
        let me = Identity::from_seed([75; 32]);
        let (near, far) = Frames::memory_pair();
        let (commands_tx, commands) = mpsc::channel(8);
        let (heard, events) = recorder();
        // Opened by address, its key accepted on an earlier open.
        let pinned = Identity::from_seed([76; 32]).public_key();
        tokio::spawn(async move {
            let setup = ViewerSetup::new("laptop", HostCheck::Pinned(pinned));
            run_viewer(near, &me, setup, events, commands).await
        });
        let (_host, mut session) = host_side(76, far).await;
        session.recv().await.unwrap();
        session
            .send(&Message::Hello {
                name: "office-pc".into(),
                screens: vec![],
            })
            .await
            .unwrap();
        session
            .send(&Message::Access { take_over: true })
            .await
            .unwrap();
        // The window sends input once it hears the host said hello, as the real one does.
        while !heard
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, ViewerEvent::Connected { .. }))
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        let typed = vec![
            InputEvent::Key {
                scan: 0x1E,
                extended: false,
                down: true,
            },
            InputEvent::Key {
                scan: 0x1E,
                extended: false,
                down: false,
            },
        ];
        commands_tx
            .send(ViewerCommand::Input(typed.clone()))
            .await
            .unwrap();
        commands_tx
            .send(ViewerCommand::Clipboard("hello".into()))
            .await
            .unwrap();
        assert_eq!(session.recv().await.unwrap(), Message::Input(typed[0]));
        assert_eq!(session.recv().await.unwrap(), Message::Input(typed[1]));
        assert_eq!(
            session.recv().await.unwrap(),
            Message::Clipboard {
                text: "hello".into()
            }
        );
    }

    #[tokio::test]
    async fn the_hosts_words_are_cleaned_before_the_window_shows_them() {
        // Right-to-left overrides and other invisible characters could reorder the text
        // around a fingerprint; and nothing a host says may be unbounded.
        let me = Identity::from_seed([79; 32]);
        let (near, far) = Frames::memory_pair();
        let (_commands_tx, commands) = mpsc::channel(8);
        let (heard, events) = recorder();
        let host_id = Identity::from_seed([80; 32]).id();
        let viewer = tokio::spawn(async move {
            let setup = ViewerSetup::new("laptop", HostCheck::Id(host_id));
            run_viewer(near, &me, setup, events, commands).await
        });
        let (_host, mut session) = host_side(80, far).await;
        session.recv().await.unwrap();
        let name = format!("office\u{202E}cp\u{2066}{}", "x".repeat(500));
        session
            .send(&Message::Hello {
                name,
                screens: vec![],
            })
            .await
            .unwrap();
        let notice = format!("look\u{200B}here\u{2028}{}", "y".repeat(5_000));
        session
            .send(&Message::Notice { text: notice })
            .await
            .unwrap();
        session
            .send(&Message::Bye {
                reason: "bye\u{202E}".into(),
            })
            .await
            .unwrap();
        assert_eq!(viewer.await.unwrap(), "bye");
        let heard = heard.lock().unwrap();
        let ViewerEvent::Connected { name, .. } = &heard[0] else {
            panic!("{heard:?}")
        };
        assert!(name.starts_with("officecp"), "{name}");
        assert_eq!(name.chars().count(), 64, "{name}");
        let ViewerEvent::Notice { text } = &heard[1] else {
            panic!("{heard:?}")
        };
        assert!(text.starts_with("lookhere"), "{text}");
        assert!(text.chars().count() <= 300, "{}", text.chars().count());
    }

    #[tokio::test]
    async fn closing_the_window_while_the_host_decides_leaves_at_once() {
        // A window closed while the host's owner is asked leaves no question behind.
        let me = Identity::from_seed([81; 32]);
        let (near, far) = Frames::memory_pair();
        let (commands_tx, commands) = mpsc::channel(8);
        let (_heard, events) = recorder();
        let host_id = Identity::from_seed([82; 32]).id();
        let viewer = tokio::spawn(async move {
            let setup = ViewerSetup::new("laptop", HostCheck::Id(host_id));
            run_viewer(near, &me, setup, events, commands).await
        });
        let (_host, mut session) = host_side(82, far).await;
        session.recv().await.unwrap();
        commands_tx.send(ViewerCommand::Close).await.unwrap();
        let ended = tokio::time::timeout(Duration::from_secs(2), viewer)
            .await
            .expect("the viewer left at once")
            .unwrap();
        assert_eq!(ended, YOU_CLOSED);
        assert!(matches!(
            session.recv().await,
            Err(LinkError::Closed) | Ok(Message::Bye { .. })
        ));
    }

    /// A viewer of `check` over memory frames, run on a task: its end, the window's
    /// commands, what it showed, and the host's end once shaken hands as `host_seed`.
    async fn viewing(
        me_seed: u8,
        host_seed: u8,
        check: HostCheck,
        quiet: Duration,
    ) -> (
        tokio::task::JoinHandle<String>,
        mpsc::Sender<ViewerCommand>,
        Arc<Mutex<Vec<ViewerEvent>>>,
        NoiseSession,
    ) {
        let me = Identity::from_seed([me_seed; 32]);
        let (near, far) = Frames::memory_pair();
        let (commands_tx, commands) = mpsc::channel(8);
        let (heard, events) = recorder();
        let viewer = tokio::spawn(async move {
            let setup = ViewerSetup {
                quiet,
                ..ViewerSetup::new("laptop", check)
            };
            run_viewer(near, &me, setup, events, commands).await
        });
        let (_host, session) = host_side(host_seed, far).await;
        (viewer, commands_tx, heard, session)
    }

    #[tokio::test]
    async fn a_second_host_with_another_key_at_the_same_address_is_blocked() {
        // A LAN impostor answering an address whose key was accepted before.
        let accepted = Identity::from_seed([84; 32]);
        let (viewer, _commands, heard, mut impostor) = viewing(
            83,
            85,
            HostCheck::Pinned(accepted.public_key()),
            QUIET_WITHIN,
        )
        .await;
        assert_eq!(viewer.await.unwrap(), KEY_CHANGED);
        assert_eq!(impostor.recv().await, Err(LinkError::Closed), "no hello");
        let impostor_key = Identity::from_seed([85; 32]);
        assert_eq!(
            heard.lock().unwrap().clone(),
            [ViewerEvent::KeyChanged {
                pinned: accepted.fingerprint(),
                fingerprint: impostor_key.fingerprint(),
                public_key: impostor_key.public_key(),
            }]
        );
    }

    #[tokio::test]
    async fn a_first_open_says_nothing_until_the_owner_trusts_the_key() {
        let (viewer, _commands, heard, mut host) =
            viewing(86, 87, HostCheck::FirstOpen, QUIET_WITHIN).await;
        assert_eq!(viewer.await.unwrap(), NOT_TRUSTED_YET);
        assert_eq!(host.recv().await, Err(LinkError::Closed), "no hello");
        let answered = Identity::from_seed([87; 32]);
        assert_eq!(
            heard.lock().unwrap().clone(),
            [ViewerEvent::NewHost {
                fingerprint: answered.fingerprint(),
                id: answered.id(),
                public_key: answered.public_key(),
            }]
        );
    }

    #[tokio::test]
    async fn the_clipboard_is_never_sent_to_an_unchecked_host() {
        let me = Identity::from_seed([88; 32]);
        let (near, far) = Frames::memory_pair();
        let (commands_tx, commands) = mpsc::channel(8);
        // The window pastes before the host has even answered.
        commands_tx
            .send(ViewerCommand::Clipboard("secret".into()))
            .await
            .unwrap();
        let (_heard, events) = recorder();
        let viewer = tokio::spawn(async move {
            let setup = ViewerSetup::new("laptop", HostCheck::FirstOpen);
            run_viewer(near, &me, setup, events, commands).await
        });
        let (_host, mut host) = host_side(89, far).await;
        assert_eq!(viewer.await.unwrap(), NOT_TRUSTED_YET);
        assert_eq!(host.recv().await, Err(LinkError::Closed), "nothing at all");
    }

    #[tokio::test]
    async fn the_clipboard_waits_until_the_host_lets_the_viewer_drive() {
        let host = Identity::from_seed([91; 32]);
        let (_viewer, commands, _heard, mut session) =
            viewing(90, 91, HostCheck::Id(host.id()), QUIET_WITHIN).await;
        session.recv().await.unwrap();
        let hello = Message::Hello {
            name: "office-pc".into(),
            screens: vec![],
        };
        session.send(&hello).await.unwrap();
        session
            .send(&Message::Access { take_over: false })
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        commands
            .send(ViewerCommand::Clipboard("not now".into()))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        session
            .send(&Message::Access { take_over: true })
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        commands
            .send(ViewerCommand::Clipboard("now".into()))
            .await
            .unwrap();
        assert_eq!(
            session.recv().await.unwrap(),
            Message::Clipboard { text: "now".into() },
            "the paste while view only never went"
        );
    }

    #[tokio::test]
    async fn a_host_that_goes_quiet_ends_the_session() {
        // The connection stays up but nothing comes: a router lost, a lid closed.
        let host = Identity::from_seed([93; 32]);
        let (viewer, _commands, _heard, mut session) =
            viewing(92, 93, HostCheck::Id(host.id()), Duration::from_millis(300)).await;
        session.recv().await.unwrap();
        let hello = Message::Hello {
            name: "office-pc".into(),
            screens: vec![],
        };
        session.send(&hello).await.unwrap();
        let ended = tokio::time::timeout(Duration::from_secs(3), viewer)
            .await
            .expect("the viewer noticed the silence")
            .unwrap();
        assert_eq!(ended, WENT_QUIET);
        drop(session);
    }

    #[test]
    fn an_address_is_pinned_by_host_and_port() {
        let pin = |text: &str| parse_target(text).unwrap().pin_name();
        assert_eq!(pin("Office-PC").as_deref(), Some("office-pc:47770"));
        assert_eq!(pin("10.0.0.2:5000").as_deref(), Some("10.0.0.2:5000"));
        assert_eq!(
            pin("ws://10.0.0.2:47770").as_deref(),
            Some("10.0.0.2:47770")
        );
        // An id checks the key itself: nothing to pin.
        assert_eq!(pin("abcdefghijklmnop"), None);
        assert_eq!(pin("abcdefghijklmnop@10.0.0.2"), None);
        let target = parse_target("office-pc").unwrap();
        assert_eq!(target.check(None), HostCheck::FirstOpen);
        assert_eq!(target.check(Some([7; 32])), HostCheck::Pinned([7; 32]));
        assert_eq!(
            parse_target("abcdefghijklmnop")
                .unwrap()
                .check(Some([7; 32])),
            HostCheck::Id("abcdefghijklmnop".into())
        );
    }

    #[tokio::test]
    async fn a_denied_viewer_hears_why() {
        let me = Identity::from_seed([77; 32]);
        let (near, far) = Frames::memory_pair();
        let (_commands_tx, commands) = mpsc::channel(8);
        let (heard, events) = recorder();
        let host_id = Identity::from_seed([78; 32]).id();
        let viewer = tokio::spawn(async move {
            let setup = ViewerSetup::new("laptop", HostCheck::Id(host_id));
            run_viewer(near, &me, setup, events, commands).await
        });
        let (_host, mut session) = host_side(78, far).await;
        session.recv().await.unwrap();
        session
            .send(&Message::Bye {
                reason: crate::DENIED.into(),
            })
            .await
            .unwrap();
        assert_eq!(viewer.await.unwrap(), crate::DENIED);
        assert!(heard.lock().unwrap().is_empty(), "nothing was shown");
    }
}
