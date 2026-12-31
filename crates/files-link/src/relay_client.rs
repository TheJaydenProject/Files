//! Files' side of the relay (DESIGN 7.9, 10): a viewer dials a host's id through it, and a
//! host keeps one registered socket waiting there, so viewers outside its LAN can reach
//! it. The relay's JSON messages are written out again here (apps/relay can't depend on
//! files-link, which needs Windows); the relay's tests run this client to prove the two
//! agree.

use std::sync::Arc;
use std::time::Duration;

use data_encoding::BASE64;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message as WsMessage;

use crate::LinkError;
use crate::identity::{Identity, encode_public_key, is_link_id};
use crate::text::{LONGEST_NOTICE, clean_text};
use crate::transport::{Frames, Socket, TlsConfig, connect};

/// What a PC signs, before the challenge's nonce, to register.
const REGISTER_CONTEXT: &[u8] = b"files-relay register v1\n";
/// Dialling an id through the relay, registration and pairing included, takes at most this.
const DIAL_WITHIN: Duration = Duration::from_secs(15);
/// A host that lost the relay tries again after 1 s, then 2, 4 and so on up to this.
const RETRY_MOST: Duration = Duration::from_secs(30);
/// "Online at the relay" lists at most this many PCs.
const MOST_ONLINE: usize = 64;

/// One message between the relay and a PC (apps/relay protocol.rs has the same).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Control {
    Challenge {
        nonce: String,
    },
    /// `wait`: this socket waits to be reached (a host); a PC dialling another says false,
    /// so its own host's waiting socket keeps its place.
    Register {
        pubkey: String,
        sig: String,
        wait: bool,
    },
    Registered {
        id: String,
    },
    Refused {
        reason: String,
    },
    Online {
        ids: Vec<String>,
    },
    Connect {
        to: String,
    },
    Paired {
        with: String,
    },
    Unknown {
        to: String,
    },
}

/// The relay's list of PCs online, as the tray may show it: Link ids only (an address
/// could make the tray dial anywhere), not this PC's own, each once, at most 64.
pub fn clean_online(ids: Vec<String>, me: &str) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    for id in ids {
        if is_link_id(&id) && id != me && !kept.contains(&id) {
            kept.push(id);
        }
        if kept.len() == MOST_ONLINE {
            break;
        }
    }
    kept
}

/// How a host keeps its place at the relay.
#[derive(Debug, Clone, Copy)]
pub struct RelayPace {
    /// A waiting socket that hears nothing for this long (the relay pings every 30 s) is
    /// taken for lost, as after a router's restart, and made again.
    pub idle: Duration,
    /// After another socket of this PC took its place ("this PC registered again"), the
    /// host waits this long before registering again, so two PCs with one key don't
    /// push each other out in a loop.
    pub evicted: Duration,
}

impl Default for RelayPace {
    fn default() -> Self {
        RelayPace {
            idle: Duration::from_secs(75),
            evicted: Duration::from_secs(30),
        }
    }
}

async fn send(socket: &mut Socket, control: &Control) -> Result<(), LinkError> {
    let text = serde_json::to_string(control)
        .map_err(|e| LinkError::Protocol(format!("a relay message couldn't be written: {e}")))?;
    socket
        .send(WsMessage::Text(text.into()))
        .await
        .map_err(|_| LinkError::RelayUnreachable)
}

/// The relay's next message; the socket closing means the relay is gone.
async fn read(socket: &mut Socket) -> Result<Control, LinkError> {
    loop {
        match socket.next().await {
            Some(Ok(WsMessage::Text(text))) => {
                return serde_json::from_str(&text).map_err(|e| {
                    LinkError::Protocol(format!("the relay sent a message Files can't read: {e}"))
                });
            }
            Some(Ok(WsMessage::Ping(_) | WsMessage::Pong(_))) => {}
            _ => return Err(LinkError::RelayUnreachable),
        }
    }
}

/// Answers the relay's challenge with `me`'s key: the id the relay knows `me` by. `wait`:
/// the socket waits there to be reached.
async fn register(socket: &mut Socket, me: &Identity, wait: bool) -> Result<String, LinkError> {
    let Control::Challenge { nonce } = read(socket).await? else {
        return Err(LinkError::Protocol("the relay sent no challenge".into()));
    };
    let nonce = BASE64
        .decode(nonce.as_bytes())
        .map_err(|_| LinkError::Protocol("the relay's challenge isn't base64".into()))?;
    let mut signed = REGISTER_CONTEXT.to_vec();
    signed.extend_from_slice(&nonce);
    let register = Control::Register {
        pubkey: encode_public_key(&me.public_key()),
        sig: BASE64.encode(&me.sign(&signed)),
        wait,
    };
    send(socket, &register).await?;
    match read(socket).await? {
        Control::Registered { id } => Ok(id),
        Control::Refused { reason } => Err(LinkError::RelayRefused(reason)),
        other => Err(LinkError::Protocol(format!(
            "the relay answered {other:?} to a registration"
        ))),
    }
}

/// Dials the PC with id `to` through the relay at `relay`, as `me`: its frames once the
/// relay has paired the two.
pub async fn dial_relay(
    relay: &str,
    me: &Identity,
    to: &str,
    tls: Option<TlsConfig>,
) -> Result<Frames, LinkError> {
    timeout(DIAL_WITHIN, dial(relay, me, to, tls))
        .await
        .map_err(|_| LinkError::RelayUnreachable)?
}

async fn dial(
    relay: &str,
    me: &Identity,
    to: &str,
    tls: Option<TlsConfig>,
) -> Result<Frames, LinkError> {
    let mut socket = connect(relay, tls)
        .await
        .map_err(|_| LinkError::RelayUnreachable)?;
    // Not waiting there: this PC's own host keeps its place while it views another.
    register(&mut socket, me, false).await?;
    send(&mut socket, &Control::Connect { to: to.to_owned() }).await?;
    loop {
        match read(&mut socket).await? {
            Control::Paired { with } if with == to => return Ok(Frames::from_websocket(socket)),
            Control::Unknown { .. } => return Err(LinkError::NotOnline(to.to_owned())),
            Control::Refused { reason } => return Err(LinkError::RelayRefused(reason)),
            Control::Online { .. } => {}
            other => {
                return Err(LinkError::Protocol(format!(
                    "the relay answered {other:?} to a connect"
                )));
            }
        }
    }
}

/// Where a host stands with its relay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelayStatus {
    Connecting,
    /// Reachable as this id.
    Online {
        id: String,
    },
    Unreachable,
    /// The relay won't serve this PC, and why.
    Refused(String),
}

impl RelayStatus {
    /// As the tray and Settings say it (DESIGN 10, Part II). A refusal comes in the
    /// relay's own words, cleaned and cut short as the host's are (R5).
    pub fn words(&self) -> String {
        match self {
            RelayStatus::Connecting => "Link: reaching the relay…".to_owned(),
            RelayStatus::Online { .. } => "Online at the relay".to_owned(),
            RelayStatus::Unreachable => LinkError::RelayUnreachable.to_string(),
            RelayStatus::Refused(reason) => clean_text(
                &LinkError::RelayRefused(reason.clone()).to_string(),
                LONGEST_NOTICE,
            ),
        }
    }
}

/// What a waiting socket heard.
enum Heard {
    Control(Control),
    /// A ping or pong: the relay is still there.
    Alive,
    /// Silent for too long, closed, or something unreadable: the relay is lost.
    Lost,
}

/// The waiting socket's next sign of life, at most `idle` away.
async fn listen(socket: &mut Socket, idle: Duration) -> Heard {
    match timeout(idle, socket.next()).await {
        Ok(Some(Ok(WsMessage::Text(text)))) => serde_json::from_str(&text)
            .map(Heard::Control)
            .unwrap_or(Heard::Lost),
        Ok(Some(Ok(WsMessage::Ping(_) | WsMessage::Pong(_)))) => Heard::Alive,
        _ => Heard::Lost,
    }
}

/// A host's place at the relay: one registered socket waiting to be reached, made again
/// at once after each viewer pairs with it, and again (after 1, 2, 4 … 30 s) whenever
/// the relay is lost, closed or silent. Dropping it leaves the relay.
pub struct RelayHost {
    status: watch::Receiver<RelayStatus>,
    online: watch::Receiver<Vec<String>>,
    incoming: mpsc::Receiver<(String, Frames)>,
    task: JoinHandle<()>,
}

impl RelayHost {
    /// Registers `me` at `relay` and keeps it there.
    pub fn start(relay: String, me: Arc<Identity>, tls: Option<TlsConfig>) -> RelayHost {
        RelayHost::start_with(relay, me, tls, RelayPace::default())
    }

    /// `start`, noticing silence and waiting after an eviction as `pace` says.
    pub fn start_with(
        relay: String,
        me: Arc<Identity>,
        tls: Option<TlsConfig>,
        pace: RelayPace,
    ) -> RelayHost {
        let (status_tx, status) = watch::channel(RelayStatus::Connecting);
        let (online_tx, online) = watch::channel(Vec::new());
        let (incoming_tx, incoming) = mpsc::channel(4);
        let task = tokio::spawn(async move {
            let mut wait = Duration::from_secs(1);
            loop {
                let reached = match connect(&relay, tls.clone()).await {
                    Ok(mut socket) => match register(&mut socket, &me, true).await {
                        Ok(id) => Ok((socket, id)),
                        Err(LinkError::RelayRefused(reason)) => Err(RelayStatus::Refused(reason)),
                        Err(_) => Err(RelayStatus::Unreachable),
                    },
                    Err(_) => Err(RelayStatus::Unreachable),
                };
                let (mut socket, id) = match reached {
                    Ok(reached) => reached,
                    Err(failed) => {
                        status_tx.send_replace(failed);
                        online_tx.send_replace(Vec::new());
                        tokio::time::sleep(wait).await;
                        wait = (wait * 2).min(RETRY_MOST);
                        continue;
                    }
                };
                wait = Duration::from_secs(1);
                status_tx.send_replace(RelayStatus::Online { id: id.clone() });
                loop {
                    match listen(&mut socket, pace.idle).await {
                        Heard::Control(Control::Online { ids }) => {
                            online_tx.send_replace(clean_online(ids, &id));
                        }
                        Heard::Control(Control::Paired { with }) => {
                            // A viewer: its frames go to the host, and a new socket waits.
                            let _ = incoming_tx
                                .send((with, Frames::from_websocket(socket)))
                                .await;
                            break;
                        }
                        Heard::Control(Control::Refused { reason }) => {
                            // Another socket of this PC took the place: wait before
                            // taking it back.
                            status_tx.send_replace(RelayStatus::Refused(reason));
                            online_tx.send_replace(Vec::new());
                            tokio::time::sleep(pace.evicted).await;
                            break;
                        }
                        Heard::Control(_) | Heard::Alive => {}
                        Heard::Lost => {
                            status_tx.send_replace(RelayStatus::Unreachable);
                            online_tx.send_replace(Vec::new());
                            tokio::time::sleep(wait).await;
                            break;
                        }
                    }
                }
            }
        });
        RelayHost {
            status,
            online,
            incoming,
            task,
        }
    }

    pub fn status(&self) -> RelayStatus {
        self.status.borrow().clone()
    }

    /// Hears each change of status.
    pub fn watch_status(&self) -> watch::Receiver<RelayStatus> {
        self.status.clone()
    }

    /// The other PCs waiting at the relay now ("Online at the relay").
    pub fn online(&self) -> Vec<String> {
        self.online.borrow().clone()
    }

    /// Hears each change of who is online.
    pub fn watch_online(&self) -> watch::Receiver<Vec<String>> {
        self.online.clone()
    }

    /// The next viewer the relay paired with this host: its id, and its frames.
    pub async fn next(&mut self) -> Option<(String, Frames)> {
        self.incoming.recv().await
    }
}

impl Drop for RelayHost {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relays_words_are_cleaned_before_anyone_shows_them() {
        // Settings, Link and the tray show why a relay refused: in its own words, which
        // could hide text or run on without end (R5).
        let words = RelayStatus::Refused("\u{202E}evil\u{7} words".into()).words();
        assert!(
            !words.contains('\u{202E}') && !words.contains('\u{7}'),
            "{words:?}"
        );
        assert!(words.contains("evil words"), "{words}");
        let long = RelayStatus::Refused("x".repeat(10_000)).words();
        assert!(
            long.chars().count() <= crate::text::LONGEST_NOTICE,
            "{long}"
        );
    }

    #[test]
    fn the_online_list_keeps_ids_only() {
        // A relay's list goes into the tray's Connect to: an address there would make the
        // tray dial it with no id to check the answer against.
        let me = "abcdefghijklmnop".to_owned();
        let ids = vec![
            "qrstuvwxyz234567".to_owned(),
            "203.0.113.5:47770".to_owned(),
            me.clone(),
            "QRSTUVWXYZ234567".to_owned(),
            "qrstuvwxyz234567".to_owned(),
            "office-pc".to_owned(),
        ];
        assert_eq!(clean_online(ids, &me), ["qrstuvwxyz234567"]);
        let base32: Vec<char> = "abcdefghijklmnopqrstuvwxyz234567".chars().collect();
        let many: Vec<String> = (0..100usize)
            .map(|n| format!("bbbbbbbbbbbbbb{}{}", base32[n / 32], base32[n % 32]))
            .collect();
        assert_eq!(clean_online(many, &me).len(), MOST_ONLINE);
    }
}
