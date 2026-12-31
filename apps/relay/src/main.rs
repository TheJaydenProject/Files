#![forbid(unsafe_code)]
//! `files-relay`: the self-hostable Link relay (DESIGN 7.9, Q-3). See README.md.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use files_relay::{MOST_PER_ADDRESS, MOST_UNREGISTERED, RelayConfig, load_tls, read_keys, serve};

/// The Link relay: pairs two Files PCs that can't reach each other and forwards their
/// end-to-end encrypted frames, which it can't read.
#[derive(Debug, Parser)]
#[command(name = "files-relay", version)]
struct Args {
    /// Where to listen.
    #[arg(long, default_value = "0.0.0.0:8443")]
    listen: SocketAddr,
    /// The certificate chain for wss:// (PEM). Without it the relay speaks plain ws://,
    /// for a TLS proxy in front of it.
    #[arg(long, value_name = "PEM", requires = "tls_key")]
    tls_cert: Option<PathBuf>,
    /// The certificate's private key (PEM).
    #[arg(long, value_name = "PEM", requires = "tls_cert")]
    tls_key: Option<PathBuf>,
    /// The PCs allowed to register: a file of their fingerprints (Settings, Link shows
    /// each PC's), one a line.
    #[arg(
        long,
        value_name = "FILE",
        required_unless_present = "open",
        conflicts_with = "open"
    )]
    keys: Option<PathBuf>,
    /// Let any PC register: only for a relay no one else can reach.
    #[arg(long)]
    open: bool,
    /// Connections not yet registered held at once, in all; more are closed at once.
    #[arg(long, value_name = "N", default_value_t = MOST_UNREGISTERED)]
    most_unregistered: usize,
    /// Connections not yet registered from one client (an IPv6 client's /64 block); 0:
    /// no cap per client, for a reverse proxy on another machine. A proxy on this box
    /// isn't counted per client.
    #[arg(long, value_name = "N", default_value_t = MOST_PER_ADDRESS)]
    most_per_address: usize,
}

fn config_of(args: &Args) -> Result<RelayConfig, String> {
    let allowed = match &args.keys {
        Some(path) => {
            let text =
                std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
            Some(read_keys(&text).map_err(|e| format!("{}, {e}", path.display()))?)
        }
        None => None,
    };
    let tls = match (&args.tls_cert, &args.tls_key) {
        (Some(cert), Some(key)) => Some(load_tls(cert, key).map_err(|e| e.to_string())?),
        _ => None,
    };
    Ok(RelayConfig {
        allowed,
        tls,
        most_unregistered: args.most_unregistered,
        most_per_address: args.most_per_address,
        ..RelayConfig::default()
    })
}

#[tokio::main]
async fn main() -> ExitCode {
    let args = Args::parse();
    let config = match config_of(&args) {
        Ok(config) => config,
        Err(e) => {
            eprintln!("files-relay: {e}");
            return ExitCode::FAILURE;
        }
    };
    let scheme = if config.tls.is_some() { "wss" } else { "ws" };
    let listener = match tokio::net::TcpListener::bind(args.listen).await {
        Ok(listener) => listener,
        Err(e) => {
            eprintln!("files-relay: can't listen on {}: {e}", args.listen);
            return ExitCode::FAILURE;
        }
    };
    let relay = serve(listener, config);
    eprintln!("files-relay: serving {scheme}:// on {}", relay.local_addr());
    let _ = tokio::signal::ctrl_c().await;
    relay.shutdown().await;
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_caps_on_unregistered_connections_are_flags() {
        let config = |flags: &[&str]| {
            let args = Args::try_parse_from([&["files-relay", "--open"], flags].concat()).unwrap();
            config_of(&args).unwrap()
        };
        let usual = config(&[]);
        assert_eq!((usual.most_unregistered, usual.most_per_address), (512, 16));
        // A proxy on another machine brings every PC from its one address (R1).
        let behind = config(&["--most-per-address", "0", "--most-unregistered", "2000"]);
        assert_eq!(
            (behind.most_unregistered, behind.most_per_address),
            (2000, 0)
        );
    }
}
