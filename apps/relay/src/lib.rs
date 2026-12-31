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
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::task::{JoinHandle, JoinSet};

pub use protocol::{Control, REGISTER_CONTEXT, check_registration, fingerprint_of, id_of};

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
    /// Connections not yet registered from one address: more are closed at once.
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
            most_unregistered: 512,
            most_per_address: 16,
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
    /// Connections not yet registered, by the address they came from.
    unregistered: Mutex<HashMap<IpAddr, usize>>,
}

impl Shared {
    fn registry(&self) -> MutexGuard<'_, registry::Registry> {
        self.registry.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn unregistered(&self) -> MutexGuard<'_, HashMap<IpAddr, usize>> {
        self.unregistered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// A place for a new connection from `address`; None when the relay holds as many
    /// unregistered connections as it takes, in all or from there.
    fn admit(self: &Arc<Self>, address: IpAddr) -> Option<Unregistered> {
        let mut counts = self.unregistered();
        let total: usize = counts.values().sum();
        let here = counts.get(&address).copied().unwrap_or(0);
        if total >= self.config.most_unregistered || here >= self.config.most_per_address {
            return None;
        }
        *counts.entry(address).or_default() += 1;
        Some(Unregistered {
            shared: Arc::clone(self),
            address,
        })
    }
}

/// A connection's place among those not yet registered; freed when it registers or goes.
pub(crate) struct Unregistered {
    shared: Arc<Shared>,
    address: IpAddr,
}

impl Drop for Unregistered {
    fn drop(&mut self) {
        let mut counts = self.shared.unregistered();
        if let Some(count) = counts.get_mut(&self.address) {
            *count -= 1;
            if *count == 0 {
                counts.remove(&self.address);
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
        unregistered: Mutex::new(HashMap::new()),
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
