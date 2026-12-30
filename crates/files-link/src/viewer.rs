//! The viewer (DESIGN 7.9): it dials a host by id through the relay or by address on the
//! LAN, checks that the PC that answered is the one it dialled, says hello, then passes
//! the host's video, notices and stats to the window and sends the window's keyboard,
//! mouse and clipboard. The window decodes the video itself (WebCodecs).

use std::time::Duration;

use tokio::sync::mpsc;

use crate::LinkError;
use crate::codec::{InputEvent, Message, Screen, Stats};
use crate::identity::{Identity, fingerprint_of, id_of};
use crate::noise::{NoiseSession, handshake_initiator};
use crate::relay_client::dial_relay;
use crate::transport::{Frames, TlsConfig, connect, dial_lan};

/// The host's owner has 60 s to answer the consent question; a little more for the rest.
const HELLO_WITHIN: Duration = Duration::from_secs(75);
/// What the window says when the host went without a goodbye.
pub const CLOSED: &str = "The other PC closed the session.";
const YOU_CLOSED: &str = "You closed the session.";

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
}

fn is_id(text: &str) -> bool {
    text.len() == 16
        && text
            .chars()
            .all(|c| c.is_ascii_lowercase() || ('2'..='7').contains(&c))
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
    /// The host said hello: its name, fingerprint and screen, and whether its key was
    /// checked against the id dialled.
    Connected {
        name: String,
        fingerprint: String,
        screen: Option<Screen>,
        checked: bool,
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

/// Runs a viewer session over `frames` until it ends: its end, in words. `expected` is
/// the id dialled; a host whose key doesn't give it is refused before anything is said.
pub async fn run_viewer(
    frames: Frames,
    me: &Identity,
    name: &str,
    expected: Option<&str>,
    events: impl Fn(ViewerEvent) + Send,
    mut commands: mpsc::Receiver<ViewerCommand>,
) -> String {
    let mut session = match handshake_initiator(frames, me).await {
        Ok(session) => session,
        Err(e) => return e.to_string(),
    };
    let host_key = session.remote_public_key();
    if let Some(id) = expected
        && id_of(&host_key) != id
    {
        session.close();
        return format!(
            "The PC that answered isn't the PC with id {id}: its fingerprint is {}.",
            fingerprint_of(&host_key)
        );
    }
    let hello = Message::Hello {
        name: name.to_owned(),
        screens: vec![],
    };
    if session.send(&hello).await.is_err() {
        return CLOSED.into();
    }
    match tokio::time::timeout(HELLO_WITHIN, session.recv()).await {
        Ok(Ok(Message::Hello { name, screens })) => events(ViewerEvent::Connected {
            name,
            fingerprint: fingerprint_of(&host_key),
            screen: screens.first().copied(),
            checked: expected.is_some(),
        }),
        Ok(Ok(Message::Bye { reason })) => return reason,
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
    stream(&mut session, &events, &mut commands).await
}

/// The session after hello: the host's messages to the window, the window's to the host.
async fn stream(
    session: &mut NoiseSession,
    events: &(impl Fn(ViewerEvent) + Send),
    commands: &mut mpsc::Receiver<ViewerCommand>,
) -> String {
    let (mut decode_ms, mut fps) = (0.0, 0);
    loop {
        tokio::select! {
            message = session.recv() => match message {
                Ok(Message::Video { ts, keyframe, au, .. }) => {
                    events(ViewerEvent::Video { ts, keyframe, au });
                }
                Ok(Message::Notice { text }) => events(ViewerEvent::Notice { text }),
                Ok(Message::Stats(theirs)) => {
                    events(ViewerEvent::Stats(theirs));
                    // Answered at once: the host times the round trip by it.
                    let mine = Stats { decode_ms, fps, ..Stats::default() };
                    if session.send(&Message::Stats(mine)).await.is_err() {
                        return CLOSED.into();
                    }
                }
                Ok(Message::Blank { on }) => events(ViewerEvent::Blank { on }),
                Ok(Message::Bye { reason }) => return reason,
                Ok(_) => {}
                Err(LinkError::Closed) => return CLOSED.into(),
                Err(e) => return e.to_string(),
            },
            command = commands.recv() => match command {
                Some(ViewerCommand::Input(inputs)) => {
                    for input in inputs {
                        if session.send(&Message::Input(input)).await.is_err() {
                            return CLOSED.into();
                        }
                    }
                }
                Some(ViewerCommand::Clipboard(text)) => {
                    if session.send(&Message::Clipboard { text }).await.is_err() {
                        return CLOSED.into();
                    }
                }
                Some(ViewerCommand::Decoded { decode_ms: ms, fps: shown }) => {
                    (decode_ms, fps) = (ms, shown);
                }
                Some(ViewerCommand::Close) | None => {
                    let bye = Message::Bye { reason: "The viewer closed the session.".into() };
                    let _ = session.send(&bye).await;
                    session.close();
                    return YOU_CLOSED.into();
                }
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
            run_viewer(near, &me, "laptop", Some(&meant.id()), events, commands).await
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
            run_viewer(near, &me, "laptop", Some(&host_id), events, commands).await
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
                screen: Some(screen),
                checked: true,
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
        let (_heard, events) = recorder();
        tokio::spawn(async move { run_viewer(near, &me, "laptop", None, events, commands).await });
        let (_host, mut session) = host_side(76, far).await;
        session.recv().await.unwrap();
        session
            .send(&Message::Hello {
                name: "office-pc".into(),
                screens: vec![],
            })
            .await
            .unwrap();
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
    async fn a_denied_viewer_hears_why() {
        let me = Identity::from_seed([77; 32]);
        let (near, far) = Frames::memory_pair();
        let (_commands_tx, commands) = mpsc::channel(8);
        let (heard, events) = recorder();
        let viewer =
            tokio::spawn(
                async move { run_viewer(near, &me, "laptop", None, events, commands).await },
            );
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
