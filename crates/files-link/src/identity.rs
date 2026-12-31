//! The Link identity (DESIGN 7.9, 8.1): `link.key` holds an Ed25519 key pair, made once
//! and readable by this user alone. Its fingerprint is the first 20 bytes of SHA-256 of
//! the public key in base32; a PC's Link id is the fingerprint's first 16 characters in
//! lower case. Noise uses the key's X25519 form.

use std::fs;
use std::io::{self, Write};
use std::path::Path;

use data_encoding::{BASE32_NOPAD, BASE64};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};
use zeroize::Zeroize;

/// The key file: the 32-byte secret seed, then the 32-byte public key.
const KEY_FILE_LEN: usize = 64;
/// Bytes of the public key's SHA-256 a fingerprint shows (DESIGN 7.9).
const FINGERPRINT_BYTES: usize = 20;
/// Characters of the fingerprint an id keeps: 80 bits.
const ID_CHARS: usize = 16;

/// This PC's Link key pair.
pub struct Identity {
    key: SigningKey,
}

/// Names the key by its fingerprint: the secret half never goes into a log.
impl std::fmt::Debug for Identity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Identity")
            .field("fingerprint", &self.fingerprint())
            .finish_non_exhaustive()
    }
}

impl Identity {
    /// The key in `path`, made there first when there is none. A new key is written to a
    /// file only this user may open, then moved into place, so no one else can read it
    /// and a write cut short leaves no half key. A damaged key file is refused, never
    /// replaced: a new key would end every pairing without a word.
    pub fn load_or_create(path: &Path) -> io::Result<Identity> {
        match fs::read(path) {
            Ok(bytes) => return Identity::from_file(bytes),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        let made = Identity::generate()?;
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }
        let tmp = path.with_extension("key.tmp");
        // A leftover of a write cut short.
        let _ = fs::remove_file(&tmp);
        let mut bytes = made.key.to_keypair_bytes();
        let written = files_win::create_private_file(&tmp).and_then(|mut file| {
            file.write_all(&bytes)?;
            file.sync_all()
        });
        bytes.zeroize();
        if let Err(e) = written {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        match files_win::move_path(&tmp, path) {
            Ok(()) => Ok(made),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                // Another Files made one meanwhile: that key is the one.
                let _ = fs::remove_file(&tmp);
                Identity::from_file(fs::read(path)?)
            }
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                Err(e)
            }
        }
    }

    /// A new key held in memory only.
    pub fn generate() -> io::Result<Identity> {
        let mut seed = [0u8; 32];
        getrandom::fill(&mut seed).map_err(|e| io::Error::other(e.to_string()))?;
        let identity = Identity::from_seed(seed);
        seed.zeroize();
        Ok(identity)
    }

    /// The key a 32-byte secret seed makes (tests use fixed ones).
    pub fn from_seed(seed: [u8; 32]) -> Identity {
        Identity {
            key: SigningKey::from_bytes(&seed),
        }
    }

    fn from_file(mut bytes: Vec<u8>) -> io::Result<Identity> {
        let damaged = || io::Error::new(io::ErrorKind::InvalidData, "link.key is damaged");
        let read = <[u8; KEY_FILE_LEN]>::try_from(bytes.as_slice())
            .map_err(|_| damaged())
            .and_then(|pair| SigningKey::from_keypair_bytes(&pair).map_err(|_| damaged()));
        bytes.zeroize();
        Ok(Identity { key: read? })
    }

    pub fn public_key(&self) -> [u8; 32] {
        self.key.verifying_key().to_bytes()
    }

    /// The fingerprint Settings, Link shows: 32 base32 characters.
    pub fn fingerprint(&self) -> String {
        fingerprint_of(&self.public_key())
    }

    /// The id other PCs dial: 16 lower-case base32 characters.
    pub fn id(&self) -> String {
        id_of(&self.public_key())
    }

    pub fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.key.sign(message).to_bytes()
    }

    /// The key's X25519 secret for Noise (DESIGN 7.9: "converted to X25519"), unclamped;
    /// X25519 clamps it as it uses it.
    pub fn noise_secret(&self) -> [u8; 32] {
        self.key.to_scalar_bytes()
    }
}

/// The X25519 public key the Ed25519 `public_key` stands for in Noise; None when the bytes
/// are no Ed25519 public key.
pub fn noise_public_of(public_key: &[u8; 32]) -> Option<[u8; 32]> {
    VerifyingKey::from_bytes(public_key)
        .ok()
        .map(|key| key.to_montgomery().to_bytes())
}

/// Whether `signature` is `public_key`'s over `message`.
pub fn verify(public_key: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> bool {
    VerifyingKey::from_bytes(public_key).is_ok_and(|key| {
        key.verify_strict(message, &Signature::from_bytes(signature))
            .is_ok()
    })
}

/// The fingerprint of `public_key` (DESIGN 7.9).
pub fn fingerprint_of(public_key: &[u8; 32]) -> String {
    let digest = Sha256::digest(public_key);
    BASE32_NOPAD.encode(&digest[..FINGERPRINT_BYTES])
}

/// The Link id of `public_key`: its fingerprint's first 16 characters, in lower case.
pub fn id_of(public_key: &[u8; 32]) -> String {
    fingerprint_of(public_key)[..ID_CHARS].to_ascii_lowercase()
}

/// Whether `text` is a Link id as written: 16 of the letters a to z and digits 2 to 7.
pub fn is_link_id(text: &str) -> bool {
    text.len() == ID_CHARS
        && text
            .chars()
            .all(|c| c.is_ascii_lowercase() || ('2'..='7').contains(&c))
}

/// A public key as state.toml writes it: base64.
pub fn encode_public_key(public_key: &[u8; 32]) -> String {
    BASE64.encode(public_key)
}

/// A public key written by `encode_public_key`; None when it isn't 32 bytes of base64.
pub fn decode_public_key(text: &str) -> Option<[u8; 32]> {
    let bytes = BASE64.decode(text.as_bytes()).ok()?;
    <[u8; 32]>::try_from(bytes.as_slice()).ok()
}

#[cfg(test)]
mod tests {
    use sha2::Digest;

    use super::*;

    #[test]
    fn key_is_created_once_and_reloaded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("link.key");
        let first = Identity::load_or_create(&path).unwrap();
        assert!(path.exists());
        let again = Identity::load_or_create(&path).unwrap();
        assert_eq!(first.public_key(), again.public_key());
        assert_eq!(first.fingerprint(), again.fingerprint());
        // The key reloaded signs for the public key made first.
        let signature = again.sign(b"hello");
        assert!(verify(&first.public_key(), b"hello", &signature));
        assert!(!verify(&first.public_key(), b"hellO", &signature));
        // Nothing half-written is left beside it.
        let names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["link.key"]);
        // Another data folder makes a key of its own.
        let elsewhere = tempfile::tempdir().unwrap();
        let other = Identity::load_or_create(&elsewhere.path().join("link.key")).unwrap();
        assert_ne!(other.public_key(), first.public_key());
    }

    #[test]
    fn a_damaged_key_file_is_reported_not_replaced() {
        // Making a new key would end every pairing without a word.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("link.key");
        std::fs::write(&path, b"not a key").unwrap();
        let refused = Identity::load_or_create(&path).expect_err("refused");
        assert_eq!(refused.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(std::fs::read(&path).unwrap(), b"not a key");
    }

    #[test]
    fn key_file_acl_is_user_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("link.key");
        Identity::load_or_create(&path).unwrap();
        let entries = files_win::dacl_entries(&path).unwrap();
        assert_eq!(entries.len(), 1, "one entry: {entries:?}");
        assert_eq!(entries[0].sid, files_win::user_sid().unwrap());
        assert!(entries[0].allows, "{entries:?}");
    }

    #[test]
    fn fingerprint_format() {
        let identity = Identity::from_seed([7; 32]);
        let fingerprint = identity.fingerprint();
        assert_eq!(fingerprint.len(), 32, "20 bytes in base32: {fingerprint}");
        assert!(
            fingerprint
                .chars()
                .all(|c| c.is_ascii_uppercase() || ('2'..='7').contains(&c)),
            "{fingerprint}"
        );
        // DESIGN 7.9: the first 20 bytes of SHA-256 of the public key, in base32.
        let digest = sha2::Sha256::digest(identity.public_key());
        assert_eq!(
            fingerprint,
            data_encoding::BASE32_NOPAD.encode(&digest[..20])
        );
        assert_eq!(fingerprint_of(&identity.public_key()), fingerprint);
        // The id is its first 16 characters in lower case: 80 bits, typed in the Id box.
        assert_eq!(identity.id(), fingerprint[..16].to_lowercase());
        assert_eq!(id_of(&identity.public_key()), identity.id());
        // A public key written in state.toml reads back as itself.
        let written = encode_public_key(&identity.public_key());
        assert_eq!(decode_public_key(&written), Some(identity.public_key()));
        assert_eq!(decode_public_key("not base64"), None);
        assert_eq!(decode_public_key("c2hvcnQ="), None, "too short");
    }
}
