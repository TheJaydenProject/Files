#![forbid(unsafe_code)]
//! The Link relay (DESIGN 7.9, Q-3): PCs register with a key they prove they hold; one
//! asks for another by id, the relay pairs their sockets and forwards the binary frames
//! between them untouched. It can't read them: they are Noise-encrypted end to end. It
//! keeps the PCs waiting to be reached in memory, and nothing else.

mod forward;
mod protocol;
mod registry;

use std::collections::HashSet;
use std::io;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::task::{JoinHandle, JoinSet};

pub use protocol::{Control, REGISTER_CONTEXT, check_registration, fingerprint_of, id_of};

/// How the relay runs.
#[derive(Debug, Default)]
pub struct RelayConfig {
    /// The fingerprints allowed to register ("PCs of one account"); None lets any PC.
    pub allowed: Option<HashSet<String>>,
    /// The certificate for wss://; None serves plain ws:// (behind a TLS proxy, or a test).
    pub tls: Option<Arc<rustls::ServerConfig>>,
    /// Every forwarded frame is copied here: for tests that prove the relay never sees
    /// plaintext. Never set by files-relay itself.
    pub tap: Option<mpsc::UnboundedSender<Vec<u8>>>,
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
}

impl Shared {
    fn registry(&self) -> MutexGuard<'_, registry::Registry> {
        self.registry.lock().unwrap_or_else(PoisonError::into_inner)
    }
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
    });
    let accepting = tokio::spawn(async move {
        // Dropped (aborting every connection) when this task is.
        let mut connections = JoinSet::new();
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    if let Ok((tcp, _)) = accepted {
                        connections.spawn(forward::connection(tcp, Arc::clone(&shared)));
                    }
                }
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
