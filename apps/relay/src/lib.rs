#![forbid(unsafe_code)]
//! The Link relay (DESIGN 7.9, Q-3): PCs register with a key they prove they hold; one
//! asks for another by id, the relay pairs their sockets and forwards the binary frames
//! between them untouched. It can't read them: they are Noise-encrypted end to end. It
//! keeps the PCs waiting to be reached in memory, and nothing else.

mod forward;
mod protocol;
mod registry;

use std::collections::{HashMap, HashSet};
use std::io;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::task::{JoinHandle, JoinSet};

pub use protocol::{Control, REGISTER_CONTEXT, check_registration, fingerprint_of, id_of};

/// Connections not yet registered the relay holds at once, unless told otherwise.
pub const MOST_UNREGISTERED: usize = 512;
/// Connections not yet registered from one client, unless told otherwise.
pub const MOST_PER_ADDRESS: usize = 16;

/// How the relay runs.
#[derive(Debug)]
pub struct RelayConfig {
    /// The fingerprints allowed to register ("PCs of one account"); None lets any PC.
    pub allowed: Option<HashSet<String>>,
    /// The certificate for wss://; None serves plain ws:// (behind a TLS proxy, or a test).
    pub tls: Option<Arc<rustls::ServerConfig>>,
    /// Every forwarded frame is copied here: for tests that prove the relay never sees
    /// plaintext. Never set by files-relay itself.
    pub tap: Option<mpsc::UnboundedSender<Vec<u8>>>,
    /// Connections not yet registered, in all: more are closed at once.
    pub most_unregistered: usize,
    /// Connections not yet registered from one client (an IPv6 client's /64 block): more
    /// are closed at once. 0: no cap per client. Connections from the relay's own box (a
    /// reverse proxy there) aren't counted per client.
    pub most_per_address: usize,
    /// TLS, the WebSocket and registering, together, within this.
    pub register_within: Duration,
    /// A waiting socket hears a ping this often, so routers keep it open and PCs know
    /// the relay is there.
    pub ping_every: Duration,
}

impl Default for RelayConfig {
    fn default() -> Self {
        RelayConfig {
            allowed: None,
            tls: None,
            tap: None,
            most_unregistered: MOST_UNREGISTERED,
            most_per_address: MOST_PER_ADDRESS,
            register_within: Duration::from_secs(10),
            ping_every: Duration::from_secs(30),
        }
    }
}

impl RelayConfig {
    /// Any PC may register.
    pub fn open() -> RelayConfig {
        RelayConfig::default()
    }

    /// Only the PCs with these fingerprints may register.
    pub fn only(fingerprints: Vec<String>) -> RelayConfig {
        RelayConfig {
            allowed: Some(fingerprints.into_iter().collect()),
            ..RelayConfig::default()
        }
    }
}

/// What every connection shares.
pub(crate) struct Shared {
    config: RelayConfig,
    registry: Mutex<registry::Registry>,
    /// Connections not yet registered: in all, and by the client they came from.
    unregistered: Mutex<Unregistering>,
}

/// The connections not yet registered.
#[derive(Default)]
struct Unregistering {
    total: usize,
    by_client: HashMap<IpAddr, usize>,
}

/// Who a connection from `address` is counted as, for the cap per client: nobody when it
/// comes from the relay's own box (a reverse proxy there brings every PC from loopback),
/// an IPv6 client by its /64 block (one client owns at least that), an IPv4 client by its
/// address, also when seen through an IPv6 socket.
fn client_of(address: IpAddr) -> Option<IpAddr> {
    let address = match address {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
        v4 => v4,
    };
    if address.is_loopback() {
        return None;
    }
    Some(match address {
        IpAddr::V6(v6) => IpAddr::V6(Ipv6Addr::from(u128::from(v6) & !u128::from(u64::MAX))),
        v4 => v4,
    })
}

impl Shared {
    fn registry(&self) -> MutexGuard<'_, registry::Registry> {
        self.registry.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn unregistered(&self) -> MutexGuard<'_, Unregistering> {
        self.unregistered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// A place for a new connection from `address`; None when the relay holds as many
    /// unregistered connections as it takes, in all or from that client.
    fn admit(self: &Arc<Self>, address: IpAddr) -> Option<Unregistered> {
        let client = client_of(address);
        let mut counts = self.unregistered();
        if counts.total >= self.config.most_unregistered {
            return None;
        }
        if let Some(client) = client {
            let here = counts.by_client.entry(client).or_default();
            if self.config.most_per_address > 0 && *here >= self.config.most_per_address {
                return None;
            }
            *here += 1;
        }
        counts.total += 1;
        Some(Unregistered {
            shared: Arc::clone(self),
            client,
        })
    }
}

/// A connection's place among those not yet registered; freed when it registers or goes.
pub(crate) struct Unregistered {
    shared: Arc<Shared>,
    client: Option<IpAddr>,
}

impl Drop for Unregistered {
    fn drop(&mut self) {
        let mut counts = self.shared.unregistered();
        counts.total -= 1;
        if let Some(client) = self.client
            && let Some(count) = counts.by_client.get_mut(&client)
        {
            *count -= 1;
            if *count == 0 {
                counts.by_client.remove(&client);
            }
        }
    }
}

/// How long the relay waits after `failures` accept errors in a row (out of file
/// handles, say): longer each time, at most a second, so it never spins.
fn accept_backoff(failures: u32) -> Duration {
    Duration::from_millis((u64::from(failures) * 50).min(1_000))
}

/// A running relay.
pub struct RelayHandle {
    address: SocketAddr,
    accepting: JoinHandle<()>,
}

impl RelayHandle {
    pub fn local_addr(&self) -> SocketAddr {
        self.address
    }

    /// Stops it: no more connections, and every open one is dropped.
    pub async fn shutdown(self) {
        self.accepting.abort();
        let _ = self.accepting.await;
    }
}

/// Serves `listener` on the current Tokio runtime until shut down.
pub fn serve(listener: TcpListener, config: RelayConfig) -> RelayHandle {
    let address = listener
        .local_addr()
        .unwrap_or_else(|_| SocketAddr::from(([0, 0, 0, 0], 0)));
    let shared = Arc::new(Shared {
        config,
        registry: Mutex::new(registry::Registry::default()),
        unregistered: Mutex::new(Unregistering::default()),
    });
    let accepting = tokio::spawn(async move {
        // Dropped (aborting every connection) when this task is.
        let mut connections = JoinSet::new();
        let mut failures = 0u32;
        loop {
            tokio::select! {
                accepted = listener.accept() => match accepted {
                    Ok((tcp, from)) => {
                        failures = 0;
                        // A flood of connections that never register is closed at once.
                        if let Some(place) = shared.admit(from.ip()) {
                            connections.spawn(forward::connection(tcp, Arc::clone(&shared), place));
                        }
                    }
                    Err(_) => {
                        failures = failures.saturating_add(1);
                        tokio::time::sleep(accept_backoff(failures)).await;
                    }
                },
                Some(_) = connections.join_next(), if !connections.is_empty() => {}
            }
        }
    });
    RelayHandle { address, accepting }
}

/// The TLS setup for a certificate chain and its private key, both PEM files.
pub fn load_tls(cert: &Path, key: &Path) -> io::Result<Arc<rustls::ServerConfig>> {
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};
    let bad = |what: &Path, e: &dyn std::fmt::Display| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{}: {e}", what.display()),
        )
    };
    let chain = CertificateDer::pem_file_iter(cert)
        .map_err(|e| bad(cert, &e))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| bad(cert, &e))?;
    let private = PrivateKeyDer::from_pem_file(key).map_err(|e| bad(key, &e))?;
    // SIMPLIFICATION: rustls marks ring deprecated for lacking post-quantum key exchange;
    // aws-lc-rs has it but carries a licence deny.toml doesn't allow (as files-net).
    // Upgrade path: another provider once one passes cargo deny.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(io::Error::other)?
        .with_no_client_auth()
        .with_single_cert(chain, private)
        .map_err(|e| bad(cert, &e))?;
    Ok(Arc::new(config))
}

/// A `--keys` file: one fingerprint a line (spaces ignored, `#` starts a comment). A line
/// that isn't a fingerprint is named, by its number.
pub fn read_keys(text: &str) -> Result<HashSet<String>, String> {
    let mut keys = HashSet::new();
    for (number, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or_default();
        let key: String = line
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_ascii_uppercase();
        if key.is_empty() {
            continue;
        }
        let is_fingerprint = key.len() == 32
            && key
                .chars()
                .all(|c| c.is_ascii_uppercase() || ('2'..='7').contains(&c));
        if !is_fingerprint {
            return Err(format!(
                "line {}: a fingerprint is 32 letters and digits 2 to 7, as Settings, Link shows it",
                number + 1
            ));
        }
        keys.insert(key);
    }
    Ok(keys)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shared_with(most_unregistered: usize, most_per_address: usize) -> Arc<Shared> {
        Arc::new(Shared {
            config: RelayConfig {
                most_unregistered,
                most_per_address,
                ..RelayConfig::open()
            },
            registry: Mutex::new(registry::Registry::default()),
            unregistered: Mutex::new(Unregistering::default()),
        })
    }

    fn admitted(shared: &Arc<Shared>, address: &str, tries: usize) -> Vec<Unregistered> {
        let address: IpAddr = address.parse().unwrap();
        (0..tries).filter_map(|_| shared.admit(address)).collect()
    }

    #[test]
    fn a_proxy_on_the_relays_box_isnt_cut_off_by_the_per_address_cap() {
        // Behind the README's reverse proxy every PC comes from 127.0.0.1 (R1): only the
        // cap in all applies there; a PC connecting straight in still gets its share.
        let shared = shared_with(10, 2);
        let mut held = Vec::new();
        for (address, tries, places) in [
            ("127.0.0.1", 5, 5),
            ("::1", 2, 2),
            ("203.0.113.7", 5, 2),
            ("127.0.0.1", 5, 1),
        ] {
            let now = admitted(&shared, address, tries);
            assert_eq!(now.len(), places, "{address}, 10 in all");
            held.extend(now);
        }
    }

    #[test]
    fn an_ipv6_client_is_counted_by_its_64_block() {
        // One client owns a /64: counted per address, it could open connections without end.
        let shared = shared_with(100, 2);
        let mut held = admitted(&shared, "2001:db8:1:2::1", 1);
        held.extend(admitted(&shared, "2001:db8:1:2::2", 1));
        assert!(admitted(&shared, "2001:db8:1:2:ffff::3", 1).is_empty());
        assert_eq!(admitted(&shared, "2001:db8:1:3::1", 1).len(), 1);
        // An IPv4 client seen through an IPv6 socket is counted as itself.
        held.extend(admitted(&shared, "::ffff:203.0.113.9", 2));
        assert!(admitted(&shared, "203.0.113.9", 1).is_empty());
        drop(held);
        assert_eq!(admitted(&shared, "2001:db8:1:2::1", 1).len(), 1, "freed");
    }

    #[test]
    fn no_cap_per_address_when_set_to_none() {
        // A proxy on another machine: every PC comes from its address.
        let shared = shared_with(10, 0);
        assert_eq!(admitted(&shared, "192.0.2.10", 8).len(), 8);
    }

    #[test]
    fn the_readme_sets_the_service_up_as_it_runs() {
        // The owner deploys from this README: a systemd DynamicUser can't read root-only
        // certificates, a renewed certificate is read only at start, the default file
        // limit is soon used up, and ring needs a C compiler.
        let readme = include_str!("../README.md");
        for needed in [
            "LoadCredential=fullchain.pem:",
            "LoadCredential=privkey.pem:",
            "%d/fullchain.pem",
            "LimitNOFILE=",
            "/etc/letsencrypt/renewal-hooks/deploy/",
            "systemctl restart files-relay",
            "build-essential",
        ] {
            assert!(readme.contains(needed), "README.md lacks {needed}");
        }
    }

    #[test]
    fn accept_errors_back_off_up_to_a_second() {
        // Out of file handles, accept fails at once each time: the relay waits instead of
        // spinning a core.
        assert_eq!(accept_backoff(1), Duration::from_millis(50));
        assert_eq!(accept_backoff(1_000), Duration::from_secs(1));
    }

    #[test]
    fn a_keys_file_takes_fingerprints_as_settings_shows_them() {
        let text = "# office\nABCD EFGH IJKL MNOP QRST UVWX YZ23 4567\n\nqrstuvwxyz234567abcdefghijklmnop # laptop\n";
        let keys = read_keys(text).unwrap();
        assert!(keys.contains("ABCDEFGHIJKLMNOPQRSTUVWXYZ234567"));
        assert!(keys.contains("QRSTUVWXYZ234567ABCDEFGHIJKLMNOP"));
        assert_eq!(keys.len(), 2);
        let wrong = read_keys("ABCDEFGH\n").unwrap_err();
        assert!(wrong.starts_with("line 1:"), "{wrong}");
        assert!(
            read_keys("ABCDEFGHIJKLMNOPQRSTUVWXYZ012345\n").is_err(),
            "0 and 1 aren't base32"
        );
    }
}
