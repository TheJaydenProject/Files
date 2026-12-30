#![forbid(unsafe_code)]
//! Link (DESIGN FR-17, 7.9): one PC sees and drives another after the host allows it,
//! over the LAN or a self-hosted relay, end-to-end encrypted with Noise.

mod identity;
mod peers;

pub use identity::{
    Identity, decode_public_key, encode_public_key, fingerprint_of, id_of, noise_public_of, verify,
};
pub use peers::{Allowed, Peer, Peers};
