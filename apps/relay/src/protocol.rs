//! The relay's own messages (DESIGN 7.9): JSON in WebSocket text frames, before two PCs
//! are paired. Files' Link client writes the same ones (crates/files-link transport.rs);
//! the relay's tests run that client against this relay to prove the two agree.

use data_encoding::{BASE32_NOPAD, BASE64};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// What a PC signs, before the challenge's nonce, to register.
pub const REGISTER_CONTEXT: &[u8] = b"files-relay register v1\n";

/// One message between the relay and a PC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Control {
    /// Relay: sign this (base64) to register.
    Challenge { nonce: String },
    /// PC: my Ed25519 public key, and its signature over the context and the nonce.
    /// `wait`: this socket waits to be reached (a host); a PC that only dials another says
    /// false, so its own host's waiting socket keeps its place.
    Register {
        pubkey: String,
        sig: String,
        #[serde(default = "waits")]
        wait: bool,
    },
    /// Relay: you are reachable as this id.
    Registered { id: String },
    /// Relay: no, and why; the relay hangs up.
    Refused { reason: String },
    /// Relay: the PCs waiting to be reached now.
    Online { ids: Vec<String> },
    /// PC: pair me with this id.
    Connect { to: String },
    /// Relay: paired; from now on binary frames go to and from this id.
    Paired { with: String },
    /// Relay: that id isn't waiting here.
    Unknown { to: String },
}

/// A registration says nothing of waiting: it waits, as before `wait` existed.
fn waits() -> bool {
    true
}

/// A public key's fingerprint: the first 20 bytes of its SHA-256, in base32.
pub fn fingerprint_of(public_key: &[u8; 32]) -> String {
    BASE32_NOPAD.encode(&Sha256::digest(public_key)[..20])
}

/// A public key's Link id: its fingerprint's first 16 characters, in lower case.
pub fn id_of(public_key: &[u8; 32]) -> String {
    fingerprint_of(public_key)[..16].to_ascii_lowercase()
}

/// The key a `register` names, once its signature over the context and `nonce` checks
/// out; else why not.
pub fn check_registration(pubkey: &str, sig: &str, nonce: &[u8]) -> Result<[u8; 32], &'static str> {
    let key = BASE64
        .decode(pubkey.as_bytes())
        .ok()
        .and_then(|bytes| <[u8; 32]>::try_from(bytes.as_slice()).ok())
        .ok_or("that isn't a public key")?;
    let signature = BASE64
        .decode(sig.as_bytes())
        .ok()
        .and_then(|bytes| <[u8; 64]>::try_from(bytes.as_slice()).ok())
        .ok_or("that isn't a signature")?;
    let verifying = VerifyingKey::from_bytes(&key).map_err(|_| "that isn't a public key")?;
    let mut signed = REGISTER_CONTEXT.to_vec();
    signed.extend_from_slice(nonce);
    verifying
        .verify_strict(&signed, &Signature::from_bytes(&signature))
        .map_err(|_| "the signature doesn't match the key")?;
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_written_as_the_client_reads_them() {
        let connect = serde_json::to_string(&Control::Connect { to: "abc".into() }).unwrap();
        assert_eq!(connect, r#"{"type":"connect","to":"abc"}"#);
        let online: Control = serde_json::from_str(r#"{"type":"online","ids":["a","b"]}"#).unwrap();
        assert_eq!(
            online,
            Control::Online {
                ids: vec!["a".into(), "b".into()]
            }
        );
    }
}
