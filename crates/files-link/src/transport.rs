//! The frames of one Link connection (DESIGN 7.9, D-28): each frame is one Noise message,
//! carried as one WebSocket binary frame, directly on the LAN (`ws://<ip>:<port>`) or
//! through the relay. Every transport comes down to two channels, so the session above
//! never knows which it rides on.

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::timeout;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::http::Uri;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

use crate::LinkError;

/// Frames waiting either way before the side that sends them waits.
const FRAMES_QUEUED: usize = 16;
/// The port a host listens on for viewers on its LAN.
pub const LAN_PORT: u16 = 47_770;
/// A connection, TLS or WebSocket handshake not done by then is given up.
const CONNECT_WITHIN: Duration = Duration::from_secs(10);
/// A frame is one Noise message (at most 65,535 bytes) and the WebSocket's own header.
const FRAME_MOST: usize = 65_535 + 1_024;

/// TLS settings for `wss://`: Windows' own certificate check when none is given.
pub type TlsConfig = Arc<rustls::ClientConfig>;

/// One connection's frames: going out, and coming in. When the far side goes, `recv`
/// says `Closed`; dropping this closes the connection.
#[derive(Debug)]
pub struct Frames {
    out: Option<mpsc::Sender<Vec<u8>>>,
    incoming: mpsc::Receiver<Vec<u8>>,
}

impl Frames {
    /// Frames sent on `out`, received from `incoming`.
    pub fn new(out: mpsc::Sender<Vec<u8>>, incoming: mpsc::Receiver<Vec<u8>>) -> Frames {
        Frames {
            out: Some(out),
            incoming,
        }
    }

    /// Two ends joined in memory, for tests and for a session within one process.
    pub fn memory_pair() -> (Frames, Frames) {
        let (a_out, b_in) = mpsc::channel(FRAMES_QUEUED);
        let (b_out, a_in) = mpsc::channel(FRAMES_QUEUED);
        (Frames::new(a_out, a_in), Frames::new(b_out, b_in))
    }

    /// The frames of a WebSocket: each binary frame is one frame; a text frame, or the
    /// socket closing, ends them.
    pub fn from_websocket<S>(socket: WebSocketStream<S>) -> Frames
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let (mut sink, mut stream) = socket.split();
        let (out, mut to_send) = mpsc::channel::<Vec<u8>>(FRAMES_QUEUED);
        let (arrived, incoming) = mpsc::channel(FRAMES_QUEUED);
        tokio::spawn(async move {
            while let Some(frame) = to_send.recv().await {
                if sink.send(WsMessage::Binary(frame.into())).await.is_err() {
                    break;
                }
            }
            let _ = sink.close().await;
        });
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    message = stream.next() => match message {
                        Some(Ok(WsMessage::Binary(frame))) => {
                            if arrived.send(Vec::from(frame)).await.is_err() {
                                break;
                            }
                        }
                        Some(Ok(WsMessage::Ping(_) | WsMessage::Pong(_))) => {}
                        _ => break,
                    },
                    // The session let go of the frames: stop reading.
                    () = arrived.closed() => break,
                }
            }
        });
        Frames::new(out, incoming)
    }

    pub(crate) async fn send(&mut self, frame: Vec<u8>) -> Result<(), LinkError> {
        let out = self.out.as_ref().ok_or(LinkError::Closed)?;
        out.send(frame).await.map_err(|_| LinkError::Closed)
    }

    pub(crate) async fn recv(&mut self) -> Result<Vec<u8>, LinkError> {
        self.incoming.recv().await.ok_or(LinkError::Closed)
    }

    /// Frames still waiting to go out: the network is that far behind.
    pub(crate) fn queued(&self) -> usize {
        self.out
            .as_ref()
            .map_or(0, |out| out.max_capacity() - out.capacity())
    }

    /// Ends the connection both ways: the far side hears `Closed`.
    pub(crate) fn close(&mut self) {
        self.out = None;
        self.incoming.close();
    }
}

pub(crate) fn ws_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(FRAME_MOST))
        .max_frame_size(Some(FRAME_MOST))
}

/// A WebSocket's stream: plain TCP, or TLS over it.
pub(crate) trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}
pub(crate) type Socket = WebSocketStream<Box<dyn Io>>;

/// rustls with ring, as files-net, checking certificates with Windows' own verifier.
fn platform_tls() -> Result<TlsConfig, String> {
    use rustls_platform_verifier::BuilderVerifierExt;
    // SIMPLIFICATION: rustls marks ring deprecated for lacking post-quantum key exchange;
    // aws-lc-rs has it but carries a licence deny.toml doesn't allow (as files-net).
    // Upgrade path: another provider once one passes cargo deny.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_platform_verifier()
        .map_err(|e| e.to_string())?
        .with_no_client_auth();
    Ok(Arc::new(config))
}

/// Opens a WebSocket to `url` (`ws://` or `wss://`); else why not, in words.
pub(crate) async fn connect(url: &str, tls: Option<TlsConfig>) -> Result<Socket, String> {
    let uri: Uri = url.parse().map_err(|_| format!("{url} isn't an address"))?;
    let secure = match uri.scheme_str() {
        Some("wss") => true,
        Some("ws") => false,
        _ => return Err(format!("{url} isn't a ws:// or wss:// address")),
    };
    let host = uri
        .host()
        .ok_or_else(|| format!("{url} names no host"))?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_owned();
    let port = uri.port_u16().unwrap_or(if secure { 443 } else { 80 });
    let tcp = timeout(CONNECT_WITHIN, TcpStream::connect((host.as_str(), port)))
        .await
        .map_err(|_| format!("{host}:{port} didn't answer"))?
        .map_err(|e| format!("{host}:{port}: {e}"))?;
    let _ = tcp.set_nodelay(true);
    let stream: Box<dyn Io> = if secure {
        let config = match tls {
            Some(config) => config,
            None => platform_tls()?,
        };
        let name = rustls::pki_types::ServerName::try_from(host.clone())
            .map_err(|_| format!("{host} isn't a name TLS can check"))?;
        let connected = timeout(
            CONNECT_WITHIN,
            tokio_rustls::TlsConnector::from(config).connect(name, tcp),
        )
        .await
        .map_err(|_| format!("{host}:{port} didn't finish TLS"))?
        .map_err(|e| format!("{host}:{port}: {e}"))?;
        Box::new(connected)
    } else {
        Box::new(tcp)
    };
    let (socket, _) = timeout(
        CONNECT_WITHIN,
        tokio_tungstenite::client_async_with_config(url, stream, Some(ws_config())),
    )
    .await
    .map_err(|_| format!("{host}:{port} didn't answer as a WebSocket"))?
    .map_err(|e| format!("{host}:{port}: {e}"))?;
    Ok(socket)
}

/// The `ws://` address of a host on the LAN: `host`, `host:port` or a `ws://` address
/// as written; port 47770 when none is given.
pub fn lan_url(address: &str) -> Result<String, LinkError> {
    let address = address.trim();
    let url = if address.to_ascii_lowercase().starts_with("ws://") {
        address.to_owned()
    } else {
        format!("ws://{address}")
    };
    let uri: Uri = url
        .parse()
        .map_err(|_| LinkError::Unreachable(format!("{address}: not an address")))?;
    if uri.host().is_none_or(str::is_empty) {
        return Err(LinkError::Unreachable(format!("{address}: no host")));
    }
    Ok(match uri.port_u16() {
        Some(_) => url,
        None => format!("ws://{}:{LAN_PORT}", uri.host().unwrap_or_default()),
    })
}

/// Dials a host on the LAN (see `lan_url`).
pub async fn dial_lan(address: &str) -> Result<Frames, LinkError> {
    let url = lan_url(address)?;
    let socket = connect(&url, None).await.map_err(LinkError::Unreachable)?;
    Ok(Frames::from_websocket(socket))
}

/// A host's listener for viewers on its LAN. Each connection's WebSocket handshake runs
/// on its own, so a slow one never holds up the next.
pub struct LanListener {
    address: SocketAddr,
    ready: mpsc::Receiver<(Frames, SocketAddr)>,
    accepting: JoinHandle<()>,
}

impl LanListener {
    pub async fn bind(address: SocketAddr) -> io::Result<LanListener> {
        let listener = TcpListener::bind(address).await?;
        let address = listener.local_addr()?;
        let (ready_tx, ready) = mpsc::channel(8);
        let accepting = tokio::spawn(async move {
            // Dropped, ending every handshake, when this task is.
            let mut handshakes = JoinSet::new();
            loop {
                tokio::select! {
                    accepted = listener.accept() => {
                        let Ok((tcp, from)) = accepted else { continue };
                        let ready_tx = ready_tx.clone();
                        handshakes.spawn(async move {
                            let _ = tcp.set_nodelay(true);
                            let socket = timeout(
                                CONNECT_WITHIN,
                                tokio_tungstenite::accept_async_with_config(tcp, Some(ws_config())),
                            )
                            .await;
                            if let Ok(Ok(socket)) = socket {
                                let _ = ready_tx.send((Frames::from_websocket(socket), from)).await;
                            }
                        });
                    }
                    Some(_) = handshakes.join_next(), if !handshakes.is_empty() => {}
                }
            }
        });
        Ok(LanListener {
            address,
            ready,
            accepting,
        })
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        Ok(self.address)
    }

    /// The next viewer's frames, and where it came from.
    pub async fn accept(&mut self) -> io::Result<(Frames, SocketAddr)> {
        self.ready
            .recv()
            .await
            .ok_or_else(|| io::Error::other("the LAN listener stopped"))
    }
}

impl Drop for LanListener {
    fn drop(&mut self) {
        self.accepting.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lan_address_gets_the_link_port_when_it_names_none() {
        assert_eq!(lan_url("192.168.1.20").unwrap(), "ws://192.168.1.20:47770");
        assert_eq!(
            lan_url("192.168.1.20:5000").unwrap(),
            "ws://192.168.1.20:5000"
        );
        assert_eq!(lan_url("office-pc").unwrap(), "ws://office-pc:47770");
        assert_eq!(
            lan_url(" ws://10.0.0.2:47770 ").unwrap(),
            "ws://10.0.0.2:47770"
        );
        assert_eq!(lan_url("[fe80::1]").unwrap(), "ws://[fe80::1]:47770");
        assert!(lan_url("").is_err());
        assert!(lan_url("not an address").is_err());
    }
}
