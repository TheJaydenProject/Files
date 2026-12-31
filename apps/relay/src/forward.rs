//! One PC's connection to the relay: TLS when the relay has a certificate, the WebSocket,
//! the challenge and registration, waiting to be reached or asking for another PC, and
//! then forwarding binary frames to and from the PC it was paired with, untouched.

use std::sync::Arc;
use std::time::Instant;

use data_encoding::BASE64;
use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout_at;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

use crate::protocol::{Control, check_registration, fingerprint_of, id_of};
use crate::registry::Pairing;
use crate::{Shared, Unregistered};

/// Control messages: this many at once, then one a second.
const CONTROL_BURST: f64 = 10.0;
const CONTROL_PER_SECOND: f64 = 1.0;
/// A frame is one Noise message (at most 65,535 bytes) and the WebSocket's own header.
const FRAME_MOST: usize = 65_535 + 1_024;
/// Frames queued from one paired socket to the other.
const PAIR_QUEUE: usize = 32;

pub fn ws_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(FRAME_MOST))
        .max_frame_size(Some(FRAME_MOST))
}

type Socket<S> = WebSocketStream<S>;

/// Serves one accepted connection to its end. TLS, the WebSocket and registering share
/// one deadline; `place` among the unregistered connections is freed once it registers.
pub async fn connection(tcp: TcpStream, shared: Arc<Shared>, place: Unregistered) {
    let _ = tcp.set_nodelay(true);
    let deadline = tokio::time::Instant::now() + shared.config.register_within;
    match shared.config.tls.clone() {
        Some(tls) => {
            let accepted =
                timeout_at(deadline, tokio_rustls::TlsAcceptor::from(tls).accept(tcp)).await;
            if let Ok(Ok(stream)) = accepted {
                serve_socket(stream, shared, deadline, place).await;
            }
        }
        None => serve_socket(tcp, shared, deadline, place).await,
    }
}

async fn serve_socket<S: AsyncRead + AsyncWrite + Unpin + Send>(
    stream: S,
    shared: Arc<Shared>,
    deadline: tokio::time::Instant,
    place: Unregistered,
) {
    let accepted = timeout_at(
        deadline,
        tokio_tungstenite::accept_async_with_config(stream, Some(ws_config())),
    )
    .await;
    let Ok(Ok(mut socket)) = accepted else {
        return;
    };
    match timeout_at(deadline, register(&mut socket, &shared)).await {
        Ok(Some((id, waits))) => {
            drop(place);
            wait_and_pair(socket, id, waits, shared).await;
        }
        _ => {
            let _ = socket.close(None).await;
        }
    }
}

async fn send<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut Socket<S>,
    control: &Control,
) -> Result<(), ()> {
    let text = serde_json::to_string(control).map_err(drop)?;
    socket
        .send(WsMessage::Text(text.into()))
        .await
        .map_err(drop)
}

/// Says why, then hangs up.
async fn refuse<S: AsyncRead + AsyncWrite + Unpin>(socket: &mut Socket<S>, reason: &str) {
    let _ = send(
        socket,
        &Control::Refused {
            reason: reason.to_owned(),
        },
    )
    .await;
    let _ = socket.close(None).await;
}

/// The next control message; None once the socket is gone or sends something else.
async fn read_control<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut Socket<S>,
) -> Option<Control> {
    loop {
        match socket.next().await? {
            Ok(WsMessage::Text(text)) => return serde_json::from_str(&text).ok(),
            Ok(WsMessage::Ping(_) | WsMessage::Pong(_)) => {}
            _ => return None,
        }
    }
}

/// The challenge and the PC's answer: its id once its key checks out (and the relay
/// serves it), and whether this socket waits to be reached.
async fn register<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut Socket<S>,
    shared: &Shared,
) -> Option<(String, bool)> {
    let mut nonce = [0u8; 32];
    getrandom::fill(&mut nonce).ok()?;
    let challenge = Control::Challenge {
        nonce: BASE64.encode(&nonce),
    };
    send(socket, &challenge).await.ok()?;
    let Some(Control::Register { pubkey, sig, wait }) = read_control(socket).await else {
        refuse(socket, "register first").await;
        return None;
    };
    let public_key = match check_registration(&pubkey, &sig, &nonce) {
        Ok(key) => key,
        Err(why) => {
            refuse(socket, why).await;
            return None;
        }
    };
    if let Some(allowed) = &shared.config.allowed
        && !allowed.contains(&fingerprint_of(&public_key))
    {
        refuse(socket, "this relay doesn't serve that PC").await;
        return None;
    }
    let id = id_of(&public_key);
    send(socket, &Control::Registered { id: id.clone() })
        .await
        .ok()?;
    Some((id, wait))
}

/// Control messages allowed: a few at once, then one a second.
struct Bucket {
    tokens: f64,
    at: Instant,
}

impl Bucket {
    fn new() -> Bucket {
        Bucket {
            tokens: CONTROL_BURST,
            at: Instant::now(),
        }
    }

    fn take(&mut self) -> bool {
        let now = Instant::now();
        let earned = now.duration_since(self.at).as_secs_f64() * CONTROL_PER_SECOND;
        self.tokens = (self.tokens + earned).min(CONTROL_BURST);
        self.at = now;
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

/// Waits to be reached (when `waits`), telling the PC who is online, until it is paired:
/// by another PC asking for it, or by asking for one itself. A socket that only dials
/// takes no waiting place, so the same PC's host keeps its own.
async fn wait_and_pair<S: AsyncRead + AsyncWrite + Unpin + Send>(
    mut socket: Socket<S>,
    id: String,
    waits: bool,
    shared: Arc<Shared>,
) {
    let (pair, mut paired_by) = oneshot::channel();
    let (generation, mut online) = {
        let mut registry = shared.registry();
        (
            waits.then(|| registry.wait(&id, pair)),
            registry.subscribe(),
        )
    };
    if waits {
        online.mark_changed();
    }
    let mut bucket = Bucket::new();
    let every = shared.config.ping_every;
    let mut ping = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
    let paired = loop {
        tokio::select! {
            pairing = &mut paired_by, if waits => match pairing {
                Ok(pairing) => break Some(pairing),
                // A newer socket of this PC registered.
                Err(_) => {
                    refuse(&mut socket, "this PC registered again").await;
                    break None;
                }
            },
            changed = online.changed(), if waits => {
                if changed.is_err() {
                    break None;
                }
                let ids = online
                    .borrow_and_update()
                    .iter()
                    .filter(|other| **other != id)
                    .cloned()
                    .collect();
                if send(&mut socket, &Control::Online { ids }).await.is_err() {
                    break None;
                }
            }
            _ = ping.tick() => {
                if socket.send(WsMessage::Ping(Vec::new().into())).await.is_err() {
                    break None;
                }
            }
            incoming = socket.next() => match incoming {
                Some(Ok(WsMessage::Text(text))) => {
                    if !bucket.take() {
                        refuse(&mut socket, "too many messages").await;
                        break None;
                    }
                    let Ok(Control::Connect { to }) = serde_json::from_str(&text) else {
                        refuse(&mut socket, "the relay doesn't take that message here").await;
                        break None;
                    };
                    match ask_for(&shared, &id, &to) {
                        Some(pairing) => break Some(pairing),
                        None => {
                            if send(&mut socket, &Control::Unknown { to }).await.is_err() {
                                break None;
                            }
                        }
                    }
                }
                Some(Ok(WsMessage::Ping(_) | WsMessage::Pong(_))) => {}
                // Gone, or a binary frame before it was paired.
                _ => break None,
            },
        }
    };
    if let Some(generation) = generation {
        shared.registry().leave(&id, generation);
    }
    match paired {
        Some(pairing) => forward(socket, pairing, &shared).await,
        None => {
            let _ = socket.close(None).await;
        }
    }
}

/// Pairs `me` with `to`'s waiting socket: my half of the pipe, or None when `to` isn't
/// waiting (or is me).
fn ask_for(shared: &Shared, me: &str, to: &str) -> Option<Pairing> {
    if to == me {
        return None;
    }
    let theirs = shared.registry().take(to)?;
    let (to_them, from_me) = mpsc::channel(PAIR_QUEUE);
    let (to_me, from_them) = mpsc::channel(PAIR_QUEUE);
    theirs
        .send(Pairing {
            with: me.to_owned(),
            to_other: to_me,
            from_other: from_me,
        })
        .ok()?;
    Some(Pairing {
        with: to.to_owned(),
        to_other: to_them,
        from_other: from_them,
    })
}

/// Says who it is paired with, then forwards binary frames both ways, untouched, until
/// either side goes. A text frame ends the pair.
async fn forward<S: AsyncRead + AsyncWrite + Unpin + Send>(
    mut socket: Socket<S>,
    mut pairing: Pairing,
    shared: &Shared,
) {
    let told = Control::Paired {
        with: pairing.with.clone(),
    };
    if send(&mut socket, &told).await.is_err() {
        return;
    }
    loop {
        tokio::select! {
            incoming = socket.next() => match incoming {
                Some(Ok(WsMessage::Binary(frame))) => {
                    let frame = Vec::from(frame);
                    if let Some(tap) = &shared.config.tap {
                        let _ = tap.send(frame.clone());
                    }
                    if pairing.to_other.send(frame).await.is_err() {
                        break;
                    }
                }
                Some(Ok(WsMessage::Ping(_) | WsMessage::Pong(_))) => {}
                _ => break,
            },
            outgoing = pairing.from_other.recv() => match outgoing {
                Some(frame) => {
                    if socket.send(WsMessage::Binary(frame.into())).await.is_err() {
                        break;
                    }
                }
                None => break,
            },
        }
    }
    let _ = socket.close(None).await;
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn control_messages_come_ten_at_once_then_slowly() {
        let mut bucket = Bucket::new();
        for _ in 0..10 {
            assert!(bucket.take());
        }
        assert!(!bucket.take(), "the eleventh at once is refused");
        bucket.at -= Duration::from_secs(2);
        assert!(bucket.take(), "two seconds later there is room again");
    }
}
