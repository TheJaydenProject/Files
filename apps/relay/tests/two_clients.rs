//! The relay end to end with Files' own Link client (DESIGN 7.9, Review Focus 1 and 4).
//! Everything listens on 127.0.0.1 port 0 and dials nothing else.

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use files_link::{
    ConsentAnswer, EncodedUnit, Host, HostCheck, HostConfig, HostContext, HostDesk, HostSettings,
    Identity, InputEvent, InputSink, LanListener, LinkError, Message, NoiseSession, Pace, Peer,
    PeerBook, RelayHost, RelayPace, RelayStatus, Screen, ScreenSource, ViewerSetup, dial_lan,
    dial_relay, handshake_initiator, handshake_responder,
};
use files_relay::{RelayConfig, RelayHandle, serve};
use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{oneshot, watch};
use tokio_tungstenite::tungstenite::Message as WsMessage;

async fn start(config: RelayConfig) -> RelayHandle {
    serve(TcpListener::bind("127.0.0.1:0").await.unwrap(), config)
}

fn url_of(relay: &RelayHandle) -> String {
    format!("ws://{}", relay.local_addr())
}

/// Waits, at most 5 s, until `ready` holds.
async fn until(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ready() {
        assert!(Instant::now() < deadline, "never happened: {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Waits until `host` is online at the relay: its id there.
async fn online(host: &RelayHost) -> String {
    until("online", || {
        matches!(host.status(), RelayStatus::Online { .. })
    })
    .await;
    match host.status() {
        RelayStatus::Online { id } => id,
        other => panic!("{other:?}"),
    }
}

/// A viewer and a host paired by the relay at `url`, after their Noise handshake.
async fn paired(
    url: &str,
    host: &mut RelayHost,
    host_identity: &Identity,
    viewer: &Identity,
) -> (NoiseSession, NoiseSession) {
    let host_id = online(host).await;
    assert_eq!(host_id, host_identity.id());
    let (viewer_frames, incoming) =
        tokio::join!(dial_relay(url, viewer, &host_id, None), host.next());
    let (from, host_frames) = incoming.expect("the host hears the viewer");
    assert_eq!(from, viewer.id());
    let (viewer_end, host_end) = tokio::join!(
        handshake_initiator(viewer_frames.unwrap(), viewer),
        handshake_responder(host_frames, host_identity)
    );
    (viewer_end.unwrap(), host_end.unwrap())
}

#[tokio::test]
async fn two_clients_pair_and_exchange_frames() {
    let relay = start(RelayConfig::open()).await;
    let url = url_of(&relay);
    let host_identity = Arc::new(Identity::from_seed([30; 32]));
    let viewer = Identity::from_seed([31; 32]);
    let mut host = RelayHost::start(url.clone(), Arc::clone(&host_identity), None);
    let (mut viewer_end, mut host_end) = paired(&url, &mut host, &host_identity, &viewer).await;
    assert_eq!(host_end.remote_public_key(), viewer.public_key());
    let hello = Message::Hello {
        name: "laptop".into(),
        screens: vec![],
    };
    viewer_end.send(&hello).await.unwrap();
    assert_eq!(host_end.recv().await.unwrap(), hello);
    // A key frame in several Noise frames, each forwarded untouched.
    let video = Message::Video {
        screen: 0,
        ts: 7,
        keyframe: true,
        au: vec![9; 200_000],
    };
    host_end.send(&video).await.unwrap();
    assert_eq!(viewer_end.recv().await.unwrap(), video);
    // The host registered again at once: a second viewer reaches it while the first stays.
    let second = Identity::from_seed([32; 32]);
    let (mut second_end, mut host_second) = paired(&url, &mut host, &host_identity, &second).await;
    second_end.send(&Message::Blank { on: true }).await.unwrap();
    assert_eq!(
        host_second.recv().await.unwrap(),
        Message::Blank { on: true }
    );
    viewer_end
        .send(&Message::Blank { on: false })
        .await
        .unwrap();
    assert_eq!(host_end.recv().await.unwrap(), Message::Blank { on: false });
}

#[tokio::test]
async fn online_lists_the_pcs_waiting_at_the_relay() {
    let relay = start(RelayConfig::open()).await;
    let url = url_of(&relay);
    let office = Arc::new(Identity::from_seed([37; 32]));
    let laptop = Arc::new(Identity::from_seed([38; 32]));
    let office_end = RelayHost::start(url.clone(), Arc::clone(&office), None);
    let laptop_end = RelayHost::start(url.clone(), Arc::clone(&laptop), None);
    until("each sees the other", || {
        office_end.online().contains(&laptop.id()) && laptop_end.online().contains(&office.id())
    })
    .await;
}

/// A WebSocket to the relay at `relay`, without Files' client.
async fn raw_socket(
    relay: &RelayHandle,
) -> tokio_tungstenite::WebSocketStream<tokio::net::TcpStream> {
    let tcp = TcpStream::connect(relay.local_addr()).await.unwrap();
    let (socket, _) = tokio_tungstenite::client_async(url_of(relay), tcp)
        .await
        .unwrap();
    socket
}

async fn read_json(
    socket: &mut tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
) -> Option<serde_json::Value> {
    loop {
        match socket.next().await? {
            Ok(WsMessage::Text(text)) => return serde_json::from_str(&text).ok(),
            Ok(WsMessage::Ping(_) | WsMessage::Pong(_)) => {}
            _ => return None,
        }
    }
}

#[tokio::test]
async fn bad_signature_is_rejected() {
    let relay = start(RelayConfig::open()).await;
    let mut socket = raw_socket(&relay).await;
    let challenge = read_json(&mut socket).await.unwrap();
    assert_eq!(challenge["type"], "challenge");
    assert!(challenge["nonce"].as_str().is_some_and(|n| !n.is_empty()));
    // Signed over another nonce: whoever holds the key never answered this challenge.
    let me = Identity::from_seed([33; 32]);
    let wrong = me.sign(b"files-relay register v1\nnot the nonce");
    let register = serde_json::json!({
        "type": "register",
        "pubkey": files_link::encode_public_key(&me.public_key()),
        "sig": data_encoding::BASE64.encode(&wrong),
    });
    socket
        .send(WsMessage::Text(register.to_string().into()))
        .await
        .unwrap();
    let answer = read_json(&mut socket).await.unwrap();
    assert_eq!(answer["type"], "refused", "{answer}");
    assert!(read_json(&mut socket).await.is_none(), "the relay hangs up");
    // It never became reachable.
    let viewer = Identity::from_seed([34; 32]);
    let url = url_of(&relay);
    assert_eq!(
        dial_relay(&url, &viewer, &me.id(), None).await.unwrap_err(),
        LinkError::NotOnline(me.id())
    );
}

#[tokio::test]
async fn a_pc_the_relay_wasnt_told_of_is_refused() {
    // "Connects PCs of one account": a relay started with --keys serves those PCs only.
    let known = Identity::from_seed([35; 32]);
    let stranger = Identity::from_seed([36; 32]);
    let relay = start(RelayConfig::only(vec![known.fingerprint()])).await;
    let url = url_of(&relay);
    let refused = dial_relay(&url, &stranger, &known.id(), None).await;
    assert!(
        matches!(refused, Err(LinkError::RelayRefused(_))),
        "{refused:?}"
    );
    let host = RelayHost::start(url.clone(), Arc::new(known), None);
    online(&host).await;
}

#[tokio::test]
async fn relay_never_sees_plaintext() {
    const MARKER: &[u8] = b"PLAINTEXT-MARKER-7f3a";
    let (tap, mut tapped) = tokio::sync::mpsc::unbounded_channel();
    let relay = start(RelayConfig {
        tap: Some(tap),
        ..RelayConfig::open()
    })
    .await;
    let url = url_of(&relay);
    let host_identity = Arc::new(Identity::from_seed([39; 32]));
    let viewer = Identity::from_seed([40; 32]);
    let mut host = RelayHost::start(url.clone(), Arc::clone(&host_identity), None);
    let (mut viewer_end, mut host_end) = paired(&url, &mut host, &host_identity, &viewer).await;
    let marker = String::from_utf8(MARKER.to_vec()).unwrap();
    let sent = [
        Message::Hello {
            name: marker.clone(),
            screens: vec![],
        },
        Message::Clipboard { text: marker },
        Message::Video {
            screen: 0,
            ts: 0,
            keyframe: true,
            au: MARKER.repeat(1_000),
        },
    ];
    for message in &sent {
        viewer_end.send(message).await.unwrap();
        assert_eq!(&host_end.recv().await.unwrap(), message);
    }
    let mut seen = 0;
    while let Ok(frame) = tapped.try_recv() {
        seen += 1;
        assert!(
            !frame.windows(MARKER.len()).any(|w| w == MARKER),
            "the relay read plaintext"
        );
    }
    assert!(seen >= 3, "the tap saw {seen} frames");
}

#[tokio::test]
async fn relay_loss_is_reported_and_lan_keeps_working() {
    // Review Focus 4: the relay goes down mid-session.
    let relay = start(RelayConfig::open()).await;
    let url = url_of(&relay);
    let host_identity = Arc::new(Identity::from_seed([41; 32]));
    let mut host = RelayHost::start(url.clone(), Arc::clone(&host_identity), None);
    let mut lan = LanListener::bind("127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    let lan_address = lan.local_addr().unwrap().to_string();
    let far = Identity::from_seed([42; 32]);
    let near = Identity::from_seed([43; 32]);
    let (mut far_viewer, _far_host) = paired(&url, &mut host, &host_identity, &far).await;
    let (near_frames, accepted) = tokio::join!(dial_lan(&lan_address), lan.accept());
    let (near_host_frames, _) = accepted.unwrap();
    let (near_viewer, near_host) = tokio::join!(
        handshake_initiator(near_frames.unwrap(), &near),
        handshake_responder(near_host_frames, &host_identity)
    );
    let (mut near_viewer, mut near_host) = (near_viewer.unwrap(), near_host.unwrap());
    relay.shutdown().await;
    // The viewer through the relay loses its session, and dialling again hears why.
    assert_eq!(far_viewer.recv().await, Err(LinkError::Closed));
    let again = dial_relay(&url, &far, &host_identity.id(), None)
        .await
        .unwrap_err();
    assert_eq!(again, LinkError::RelayUnreachable);
    assert_eq!(again.to_string(), "Link: relay unreachable");
    // The host's tray says the same.
    until("the host sees the relay is gone", || {
        host.status() == RelayStatus::Unreachable
    })
    .await;
    assert_eq!(host.status().words(), "Link: relay unreachable");
    // The LAN session never noticed.
    near_viewer
        .send(&Message::Blank { on: true })
        .await
        .unwrap();
    assert_eq!(near_host.recv().await.unwrap(), Message::Blank { on: true });
    let still = Message::Notice {
        text: "still here".into(),
    };
    near_host.send(&still).await.unwrap();
    assert_eq!(near_viewer.recv().await.unwrap(), still);
}

#[tokio::test]
async fn a_viewer_whose_relay_goes_says_so() {
    // Review Focus 4, as the viewer's window words it.
    let relay = start(RelayConfig::open()).await;
    let url = url_of(&relay);
    let host_identity = Arc::new(Identity::from_seed([46; 32]));
    let mut host = RelayHost::start(url.clone(), Arc::clone(&host_identity), None);
    let host_id = online(&host).await;
    let viewer = Identity::from_seed([47; 32]);
    let target = files_link::Target::Relay {
        id: host_id.clone(),
    };
    let (frames, incoming) = tokio::join!(
        files_link::dial_target(&target, &viewer, Some((url.as_str(), None))),
        host.next()
    );
    let (_, host_frames) = incoming.unwrap();
    let serving = tokio::spawn({
        let host_identity = Arc::clone(&host_identity);
        async move {
            let mut session = handshake_responder(host_frames, &host_identity)
                .await
                .unwrap();
            session.recv().await.unwrap();
            let hello = Message::Hello {
                name: "office-pc".into(),
                screens: vec![],
            };
            session.send(&hello).await.unwrap();
            // Held until the relay drops it.
            let _ = session.recv().await;
        }
    });
    let (_commands, commands) = tokio::sync::mpsc::channel(4);
    let (connected_tx, mut connected) = tokio::sync::mpsc::unbounded_channel();
    let viewing = tokio::spawn({
        let host_id = host_id.clone();
        async move {
            files_link::run_viewer(
                frames.unwrap(),
                &viewer,
                ViewerSetup::new("laptop", HostCheck::Id(host_id)),
                move |event| {
                    let _ = connected_tx.send(event);
                },
                commands,
            )
            .await
        }
    });
    assert!(matches!(
        connected.recv().await,
        Some(files_link::ViewerEvent::Connected { by_id: true, .. })
    ));
    relay.shutdown().await;
    let ended = viewing.await.unwrap();
    assert_eq!(ended, files_link::CLOSED);
    let said = files_link::explain_end(ended, &target, Some((url.as_str(), None))).await;
    assert_eq!(said, "Link: relay unreachable");
    serving.await.unwrap();
}

/// A TCP proxy on 127.0.0.1 in front of `to`. Once `stalled`, it holds every connection
/// open and forwards nothing: a router gone without closing anything.
struct Proxy {
    address: SocketAddr,
    stalled: Arc<AtomicBool>,
}

async fn pump(
    mut from: tokio::net::tcp::OwnedReadHalf,
    mut to: tokio::net::tcp::OwnedWriteHalf,
    stalled: Arc<AtomicBool>,
) {
    let mut buffer = vec![0u8; 16 * 1024];
    while let Ok(read) = from.read(&mut buffer).await {
        if read == 0 {
            break;
        }
        if stalled.load(Ordering::SeqCst) {
            // Bytes in, nothing out, nothing closed.
            std::future::pending::<()>().await;
        }
        if to.write_all(&buffer[..read]).await.is_err() {
            break;
        }
    }
}

async fn proxy(to: SocketAddr) -> Proxy {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let stalled = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stalled);
    tokio::spawn(async move {
        while let Ok((inbound, _)) = listener.accept().await {
            let Ok(outbound) = TcpStream::connect(to).await else {
                continue;
            };
            let (in_read, in_write) = inbound.into_split();
            let (out_read, out_write) = outbound.into_split();
            tokio::spawn(pump(in_read, out_write, Arc::clone(&flag)));
            tokio::spawn(pump(out_read, in_write, Arc::clone(&flag)));
        }
    });
    Proxy { address, stalled }
}

/// A host's PCs and desk for these tests: every PC allowed, a still picture, input that
/// goes nowhere.
struct EveryPc;

impl PeerBook for EveryPc {
    fn allows(&self, _: &[u8; 32]) -> bool {
        true
    }
    fn pin(&self, _: Peer) {}
    fn seen(&self, _: &[u8; 32]) {}
}

struct Still;

impl ScreenSource for Still {
    fn screen(&self) -> Screen {
        Screen {
            width: 64,
            height: 36,
        }
    }
    fn next_unit(&mut self, keyframe: bool) -> io::Result<Option<EncodedUnit>> {
        Ok(Some(EncodedUnit {
            au: vec![0, 0, 0, 1, 0x65],
            keyframe,
            ts_us: 0,
            encode_ms: 0.0,
        }))
    }
    fn set_bitrate(&mut self, _: u32) {}
}

struct Nowhere;

impl InputSink for Nowhere {
    fn apply(&mut self, _: &InputEvent) -> io::Result<()> {
        Ok(())
    }
}

struct StillDesk;

impl HostDesk for StillDesk {
    fn open(&self) -> io::Result<(Box<dyn ScreenSource>, Box<dyn InputSink>)> {
        Ok((Box::new(Still), Box::new(Nowhere)))
    }
    fn set_clipboard(&self, _: &str) -> io::Result<()> {
        Ok(())
    }
}

fn host_context(settings: watch::Receiver<HostSettings>) -> HostContext {
    HostContext {
        peers: Arc::new(EveryPc),
        ask: Arc::new(|_| {
            let (answer, asked) = oneshot::channel();
            let _ = answer.send(ConsentAnswer::Deny);
            asked
        }),
        settings,
        events: Arc::new(|_| Ok(())),
        desk: Arc::new(StillDesk),
        pace: Pace::default(),
    }
}

#[tokio::test]
async fn a_relay_gone_silent_is_noticed_and_the_lan_keeps_working() {
    // Review Focus 4 as it happens: the router between the host and the relay goes, with
    // no FIN and no RST, while the host serves the LAN and the relay together.
    let relay = start(RelayConfig {
        ping_every: Duration::from_millis(200),
        ..RelayConfig::open()
    })
    .await;
    let between = proxy(relay.local_addr()).await;
    let (_settings, settings) = watch::channel(HostSettings {
        name: "office-pc".into(),
        take_over: false,
        blank: false,
    });
    let host = Host::start(
        Arc::new(Identity::from_seed([48; 32])),
        HostConfig {
            lan: Some("127.0.0.1:0".parse().unwrap()),
            relay: Some((format!("ws://{}", between.address), None)),
            relay_pace: RelayPace {
                idle: Duration::from_millis(800),
                evicted: Duration::from_secs(30),
            },
        },
        host_context(settings),
    )
    .await
    .unwrap();
    until("online at the relay", || {
        matches!(host.relay_status(), Some(RelayStatus::Online { .. }))
    })
    .await;
    tokio::time::sleep(Duration::from_millis(1_200)).await;
    assert!(
        matches!(host.relay_status(), Some(RelayStatus::Online { .. })),
        "the relay's pings keep it online"
    );
    between.stalled.store(true, Ordering::SeqCst);
    until("the host noticed the silence", || {
        host.relay_status() == Some(RelayStatus::Unreachable)
    })
    .await;
    // The LAN never noticed: a viewer there still opens a session.
    let viewer = Identity::from_seed([49; 32]);
    let frames = dial_lan(&host.lan_address().unwrap().to_string())
        .await
        .unwrap();
    let mut session = handshake_initiator(frames, &viewer).await.unwrap();
    let hello = Message::Hello {
        name: "laptop".into(),
        screens: vec![],
    };
    session.send(&hello).await.unwrap();
    assert!(matches!(session.recv().await, Ok(Message::Hello { .. })));
}

#[tokio::test]
async fn a_viewer_whose_relay_goes_silent_says_so() {
    let relay = start(RelayConfig::open()).await;
    let url = url_of(&relay);
    let between = proxy(relay.local_addr()).await;
    let host_identity = Arc::new(Identity::from_seed([55; 32]));
    let mut host = RelayHost::start(url.clone(), Arc::clone(&host_identity), None);
    let host_id = online(&host).await;
    let viewer = Identity::from_seed([56; 32]);
    let through = format!("ws://{}", between.address);
    let (frames, incoming) =
        tokio::join!(dial_relay(&through, &viewer, &host_id, None), host.next());
    let (_, host_frames) = incoming.unwrap();
    tokio::spawn({
        let host_identity = Arc::clone(&host_identity);
        async move {
            let mut session = handshake_responder(host_frames, &host_identity)
                .await
                .unwrap();
            session.recv().await.unwrap();
            let hello = Message::Hello {
                name: "office-pc".into(),
                screens: vec![],
            };
            session.send(&hello).await.unwrap();
            loop {
                tokio::time::sleep(Duration::from_millis(100)).await;
                let stats = Message::Stats(files_link::Stats::default());
                if session.send(&stats).await.is_err() {
                    break;
                }
            }
        }
    });
    let (_commands, commands) = tokio::sync::mpsc::channel(4);
    let (connected_tx, mut connected) = tokio::sync::mpsc::unbounded_channel();
    let viewing = tokio::spawn(async move {
        let setup = ViewerSetup {
            quiet: Duration::from_millis(600),
            ..ViewerSetup::new("laptop", HostCheck::Id(host_id))
        };
        files_link::run_viewer(
            frames.unwrap(),
            &viewer,
            setup,
            move |event| {
                let _ = connected_tx.send(event);
            },
            commands,
        )
        .await
    });
    assert!(matches!(
        connected.recv().await,
        Some(files_link::ViewerEvent::Connected { .. })
    ));
    between.stalled.store(true, Ordering::SeqCst);
    let ended = tokio::time::timeout(Duration::from_secs(5), viewing)
        .await
        .expect("the viewer noticed the silence")
        .unwrap();
    assert_eq!(ended, files_link::WENT_QUIET);
}

#[tokio::test]
async fn a_pc_that_serves_and_views_keeps_its_place_at_the_relay() {
    let relay = start(RelayConfig::open()).await;
    let url = url_of(&relay);
    let office = Arc::new(Identity::from_seed([50; 32]));
    let laptop = Arc::new(Identity::from_seed([51; 32]));
    let office_host = RelayHost::start(url.clone(), Arc::clone(&office), None);
    let mut laptop_host = RelayHost::start(url.clone(), Arc::clone(&laptop), None);
    online(&office_host).await;
    let laptop_id = online(&laptop_host).await;
    // The office views the laptop through the same relay, with its own key.
    let (frames, incoming) = tokio::join!(
        dial_relay(&url, &office, &laptop_id, None),
        laptop_host.next()
    );
    frames.unwrap();
    incoming.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        matches!(office_host.status(), RelayStatus::Online { .. }),
        "{:?}",
        office_host.status()
    );
    let third = Identity::from_seed([52; 32]);
    let reached = dial_relay(&url, &third, &office.id(), None).await;
    assert!(reached.is_ok(), "{reached:?}");
}

#[tokio::test]
async fn a_host_whose_place_was_taken_waits_before_coming_back() {
    // Two PCs sharing one link.key: without a wait they push each other out in a loop.
    let relay = start(RelayConfig::open()).await;
    let url = url_of(&relay);
    let twin = Arc::new(Identity::from_seed([53; 32]));
    let pace = RelayPace {
        idle: Duration::from_secs(75),
        evicted: Duration::from_secs(5),
    };
    let first = RelayHost::start_with(url.clone(), Arc::clone(&twin), None, pace);
    online(&first).await;
    let second = RelayHost::start_with(url.clone(), Arc::clone(&twin), None, pace);
    until("the first was pushed out", || {
        matches!(first.status(), RelayStatus::Refused(_))
    })
    .await;
    online(&second).await;
    // For a whole second the second keeps its place: the first waits.
    let watched_until = Instant::now() + Duration::from_secs(1);
    while Instant::now() < watched_until {
        assert!(
            matches!(second.status(), RelayStatus::Online { .. }),
            "the second lost its place: {:?}",
            second.status()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        matches!(first.status(), RelayStatus::Refused(_)),
        "{:?}",
        first.status()
    );
}

#[tokio::test]
async fn a_flood_is_cut_off_at_the_cap() {
    // Over loopback, as a PC behind a reverse proxy on the relay's box: the cap on
    // connections not yet registered still holds there (R1).
    let relay = start(RelayConfig {
        most_unregistered: 4,
        ..RelayConfig::open()
    })
    .await;
    let mut idle = Vec::new();
    for _ in 0..4 {
        idle.push(TcpStream::connect(relay.local_addr()).await.unwrap());
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    let mut fifth = TcpStream::connect(relay.local_addr()).await.unwrap();
    let mut byte = [0u8; 1];
    let read = tokio::time::timeout(Duration::from_secs(2), fifth.read(&mut byte)).await;
    assert!(
        matches!(read, Ok(Ok(0)) | Ok(Err(_))),
        "the fifth was closed at once: {read:?}"
    );
    drop(idle);
}

#[tokio::test]
async fn one_deadline_covers_the_websocket_and_registering() {
    let relay = start(RelayConfig {
        register_within: Duration::from_millis(800),
        ..RelayConfig::open()
    })
    .await;
    let tcp = TcpStream::connect(relay.local_addr()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (mut socket, _) = tokio_tungstenite::client_async(url_of(&relay), tcp)
        .await
        .unwrap();
    let challenge = read_json(&mut socket).await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let me = Identity::from_seed([54; 32]);
    let nonce = data_encoding::BASE64
        .decode(challenge["nonce"].as_str().unwrap().as_bytes())
        .unwrap();
    let mut signed = b"files-relay register v1\n".to_vec();
    signed.extend_from_slice(&nonce);
    let register = serde_json::json!({
        "type": "register",
        "pubkey": files_link::encode_public_key(&me.public_key()),
        "sig": data_encoding::BASE64.encode(&me.sign(&signed)),
        "wait": true,
    });
    let _ = socket
        .send(WsMessage::Text(register.to_string().into()))
        .await;
    let answer = read_json(&mut socket).await;
    assert!(
        !matches!(&answer, Some(a) if a["type"] == "registered"),
        "800 ms in all, not each: {answer:?}"
    );
}

// ring is what Files' TLS uses (see load_tls); rustls marks it deprecated.
#[allow(deprecated)]
#[tokio::test]
async fn a_relay_with_tls_pairs_over_wss() {
    let made = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_owned()]).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (cert, key) = (dir.path().join("cert.pem"), dir.path().join("key.pem"));
    std::fs::write(&cert, made.cert.pem()).unwrap();
    std::fs::write(&key, made.signing_key.serialize_pem()).unwrap();
    let tls = files_relay::load_tls(&cert, &key).unwrap();
    let relay = start(RelayConfig {
        tls: Some(tls),
        ..RelayConfig::open()
    })
    .await;
    let url = format!("wss://127.0.0.1:{}", relay.local_addr().port());
    // The client trusts this certificate alone.
    let mut roots = rustls::RootCertStore::empty();
    roots.add(made.cert.der().clone()).unwrap();
    let client = Arc::new(
        rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth(),
    );
    let host_identity = Arc::new(Identity::from_seed([44; 32]));
    let viewer = Identity::from_seed([45; 32]);
    let mut host = RelayHost::start(
        url.clone(),
        Arc::clone(&host_identity),
        Some(client.clone()),
    );
    let host_id = online(&host).await;
    let (viewer_frames, incoming) = tokio::join!(
        dial_relay(&url, &viewer, &host_id, Some(client)),
        host.next()
    );
    let (_, host_frames) = incoming.unwrap();
    let (viewer_end, host_end) = tokio::join!(
        handshake_initiator(viewer_frames.unwrap(), &viewer),
        handshake_responder(host_frames, &host_identity)
    );
    let (mut viewer_end, mut host_end) = (viewer_end.unwrap(), host_end.unwrap());
    viewer_end.send(&Message::Blank { on: true }).await.unwrap();
    assert_eq!(host_end.recv().await.unwrap(), Message::Blank { on: true });
}
