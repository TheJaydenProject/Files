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
use crate::identity::{Identity, encode_public_key};
use crate::transport::{Frames, Socket, TlsConfig, connect};

/// What a PC signs, before the challenge's nonce, to register.
const REGISTER_CONTEXT: &[u8] = b"files-relay register v1\n";
/// Dialling an id through the relay, registration and pairing included, takes at most this.
const DIAL_WITHIN: Duration = Duration::from_secs(15);
/// A host that lost the relay tries again after 1 s, then 2, 4 and so on up to this.
const RETRY_MOST: Duration = Duration::from_secs(30);

/// One message between the relay and a PC (apps/relay protocol.rs has the same).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Control {
    Challenge { nonce: String },
    Register { pubkey: String, sig: String },
    Registered { id: String },
    Refused { reason: String },
    Online { ids: Vec<String> },
    Connect { to: String },
    Paired { with: String },
    Unknown { to: String },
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

/// Answers the relay's challenge with `me`'s key: the id the relay knows `me` by.
async fn register(socket: &mut Socket, me: &Identity) -> Result<String, LinkError> {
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
    register(&mut socket, me).await?;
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
    /// As the tray and Settings say it (DESIGN 10, Part II).
    pub fn words(&self) -> String {
        match self {
            RelayStatus::Connecting => "Link: reaching the relay…".to_owned(),
            RelayStatus::Online { .. } => "Online at the relay".to_owned(),
            RelayStatus::Unreachable => LinkError::RelayUnreachable.to_string(),
            RelayStatus::Refused(reason) => LinkError::RelayRefused(reason.clone()).to_string(),
        }
    }
}

/// A host's place at the relay: one registered socket waiting to be reached, made again
/// at once after each viewer pairs with it, and again (after 1, 2, 4 … 30 s) whenever
/// the relay is lost. Dropping it leaves the relay.
pub struct RelayHost {
    status: watch::Receiver<RelayStatus>,
    online: watch::Receiver<Vec<String>>,
    incoming: mpsc::Receiver<(String, Frames)>,
    task: JoinHandle<()>,
}

impl RelayHost {
    /// Registers `me` at `relay` and keeps it there.
    pub fn start(relay: String, me: Arc<Identity>, tls: Option<TlsConfig>) -> RelayHost {
        let (status_tx, status) = watch::channel(RelayStatus::Connecting);
        let (online_tx, online) = watch::channel(Vec::new());
        let (incoming_tx, incoming) = mpsc::channel(4);
        let task = tokio::spawn(async move {
            let mut wait = Duration::from_secs(1);
            loop {
                let reached = match connect(&relay, tls.clone()).await {
                    Ok(mut socket) => match register(&mut socket, &me).await {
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
                status_tx.send_replace(RelayStatus::Online { id });
                loop {
                    match read(&mut socket).await {
                        Ok(Control::Online { ids }) => {
                            online_tx.send_replace(ids);
                        }
                        Ok(Control::Paired { with }) => {
                            // A viewer: its frames go to the host, and a new socket waits.
                            let _ = incoming_tx
                                .send((with, Frames::from_websocket(socket)))
                                .await;
                            break;
                        }
                        Ok(Control::Refused { reason }) => {
                            status_tx.send_replace(RelayStatus::Refused(reason));
                            break;
                        }
                        Ok(_) => {}
                        Err(_) => {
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
