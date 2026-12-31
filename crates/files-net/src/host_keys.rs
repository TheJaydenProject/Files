//! Host keys (DESIGN 11 "SSH host keys"): a server's key is known when `known_hosts` or
//! state.toml's `[ssh_keys]` holds it, new when neither holds a key of its type, and
//! changed when one holds a different key of that type, which blocks the connection.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

use russh::keys::{HashAlg, PublicKey};

/// A key's SHA-256 fingerprint as OpenSSH prints it: `SHA256:` and unpadded base64.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fingerprint(pub String);

impl fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// `key`'s SHA-256 fingerprint.
pub fn fingerprint(key: &PublicKey) -> Fingerprint {
    Fingerprint(key.fingerprint(HashAlg::Sha256).to_string())
}

/// What Files knows of a server's key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostKeyCheck {
    Known,
    /// No key of this type is recorded for the server: the person confirms it first.
    New(Fingerprint),
    /// Another key of this type is recorded: blocked until accepted deliberately.
    Changed {
        old: Fingerprint,
        new: Fingerprint,
    },
    /// A known_hosts file marks this very key `@revoked`: always blocked.
    Revoked(Fingerprint),
}

/// The keys Files trusts: `known_hosts` files, read only, and the keys pinned in
/// state.toml's `[ssh_keys]` after the person confirmed them.
#[derive(Debug, Clone, Default)]
pub struct HostKeys {
    known_hosts: Vec<PathBuf>,
    pinned: BTreeMap<String, String>,
}

impl HostKeys {
    pub fn new(known_hosts: Vec<PathBuf>, pinned: BTreeMap<String, String>) -> HostKeys {
        HostKeys {
            known_hosts,
            pinned,
        }
    }

    /// What is known of `key`, presented by `host` on `port`. Any recorded key that isn't
    /// this one makes it changed, whatever its type: a server offering only another type
    /// of key is how a man in the middle would avoid the block.
    pub fn check(&self, host: &str, port: u16, key: &PublicKey) -> HostKeyCheck {
        let recorded = self.recorded(host, port);
        let same = |r: &Recorded| r.key.key_data() == key.key_data();
        if recorded.iter().any(|r| r.revoked && same(r)) {
            return HostKeyCheck::Revoked(described(key));
        }
        if recorded.iter().any(|r| !r.revoked && same(r)) {
            return HostKeyCheck::Known;
        }
        // The recorded key of the same type when there is one, else the first recorded.
        let old = recorded
            .iter()
            .filter(|r| !r.revoked)
            .find(|r| r.key.algorithm() == key.algorithm())
            .or_else(|| recorded.iter().find(|r| !r.revoked));
        match old {
            Some(old) => HostKeyCheck::Changed {
                old: described(&old.key),
                new: described(key),
            },
            None => HostKeyCheck::New(fingerprint(key)),
        }
    }

    /// The types of the keys recorded for `host:port`, to ask the server for those first.
    pub fn recorded_algorithms(&self, host: &str, port: u16) -> Vec<russh::keys::Algorithm> {
        let mut out: Vec<russh::keys::Algorithm> = Vec::new();
        for r in self.recorded(host, port).into_iter().filter(|r| !r.revoked) {
            if !out.contains(&r.key.algorithm()) {
                out.push(r.key.algorithm());
            }
        }
        out
    }

    /// Pins `key` for `host:port`, as the person confirmed it; the `[ssh_keys]` entry to
    /// keep: `"host:port" = "<type> <base64> SHA256:<fingerprint>"`.
    pub fn pin(&mut self, host: &str, port: u16, key: &PublicKey) -> (String, String) {
        let bare = PublicKey::new(key.key_data().clone(), "");
        let line = bare
            .to_openssh()
            .map(|text| text.trim().to_owned())
            .unwrap_or_default();
        let value = format!("{line} {}", fingerprint(key));
        let name = pin_name(host, port);
        self.pinned.insert(name.clone(), value.clone());
        (name, value)
    }

    /// Forgets the keys recorded for `host:port`, pinned or in known_hosts (which Files
    /// never edits): the entry becomes "forgotten", so the next connection asks about the
    /// key the server offers, as for a server Files hasn't met. False when nothing was
    /// recorded.
    pub fn forget(&mut self, host: &str, port: u16) -> bool {
        let had = !self.recorded(host, port).is_empty();
        self.pinned
            .insert(pin_name(host, port), FORGOTTEN.to_owned());
        had
    }

    /// The `[ssh_keys]` entry for `host:port` as it stands, to keep it in state.toml.
    pub fn entry(&self, host: &str, port: u16) -> (String, Option<String>) {
        let name = pin_name(host, port);
        let value = self.pinned.get(&name).cloned();
        (name, value)
    }

    /// The `[ssh_keys]` table as it stands.
    pub fn pinned(&self) -> &BTreeMap<String, String> {
        &self.pinned
    }

    /// Every key recorded for `host:port`: the pinned one, then known_hosts' in order.
    fn recorded(&self, host: &str, port: u16) -> Vec<Recorded> {
        let host = host.to_ascii_lowercase();
        // As known_hosts writes a host: bare on port 22, else [host]:port.
        let written = if port == 22 {
            host.clone()
        } else {
            format!("[{host}]:{port}")
        };
        let mut out = Vec::new();
        let pinned = self.pinned.get(&pin_name(&host, port));
        // Forgotten on purpose: known_hosts' keys for it are set aside too, all but the
        // @revoked ones, which are refused whatever was forgotten (review A-M6).
        let is_forgotten = pinned.map(String::as_str) == Some(FORGOTTEN);
        if let Some(key) = pinned.and_then(|value| key_of(value)) {
            out.push(Recorded {
                key,
                revoked: false,
            });
        }
        for path in &self.known_hosts {
            // A missing or unreadable known_hosts simply knows nothing.
            let Ok(text) = std::fs::read_to_string(path) else {
                continue;
            };
            for line in text.lines() {
                if let Some(recorded) = known_hosts_line(line, &written)
                    && (recorded.revoked || !is_forgotten)
                {
                    out.push(recorded);
                }
            }
        }
        out
    }
}

struct Recorded {
    key: PublicKey,
    revoked: bool,
}

/// `[ssh_keys]` names: the host in lower case, a colon, the port.
fn pin_name(host: &str, port: u16) -> String {
    format!("{}:{port}", host.to_ascii_lowercase())
}

/// The `[ssh_keys]` value of a server whose keys were forgotten on purpose.
const FORGOTTEN: &str = "forgotten";

/// A key as a changed-key message shows it: its type and fingerprint.
fn described(key: &PublicKey) -> Fingerprint {
    Fingerprint(format!("{} {}", key.algorithm().as_str(), fingerprint(key)))
}

/// The key of a `type base64 [anything]` text.
fn key_of(text: &str) -> Option<PublicKey> {
    let mut fields = text.split_whitespace();
    let _type = fields.next()?;
    russh::keys::parse_public_key_base64(fields.next()?).ok()
}

/// One known_hosts line's key, when its hosts include `written` (a host as known_hosts
/// writes it). `@cert-authority` lines hold no host key; `@revoked` ones a key to refuse.
fn known_hosts_line(line: &str, written: &str) -> Option<Recorded> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let mut fields = line.split_whitespace();
    let mut hosts = fields.next()?;
    let mut revoked = false;
    if let Some(marker) = hosts.strip_prefix('@') {
        match marker {
            "revoked" => revoked = true,
            _ => return None,
        }
        hosts = fields.next()?;
    }
    let _type = fields.next()?;
    let data = fields.next()?;
    if !hosts_match(hosts, written) {
        return None;
    }
    let key = russh::keys::parse_public_key_base64(data).ok()?;
    Some(Recorded { key, revoked })
}

/// A comma list of patterns, hashed (`|1|salt|hash`) or with `*`, `?` and `!`.
fn hosts_match(patterns: &str, written: &str) -> bool {
    let mut matched = false;
    for pattern in patterns.split(',') {
        if let Some(hashed) = pattern.strip_prefix("|1|") {
            matched |= hashed_matches(hashed, written);
            continue;
        }
        let pattern = pattern.to_ascii_lowercase();
        match pattern.strip_prefix('!') {
            Some(excluded) if crate::ssh_config::glob(excluded, written) => return false,
            Some(_) => {}
            None => matched |= crate::ssh_config::glob(&pattern, written),
        }
    }
    matched
}

/// `salt|hash`, both base64: the HMAC-SHA1 of the host under the salt.
fn hashed_matches(salt_and_hash: &str, written: &str) -> bool {
    use hmac::{KeyInit, Mac};
    let Some((salt, hash)) = salt_and_hash.split_once('|') else {
        return false;
    };
    let decode = |s: &str| data_encoding::BASE64.decode(s.as_bytes()).ok();
    let (Some(salt), Some(hash)) = (decode(salt), decode(hash)) else {
        return false;
    };
    let Ok(mut mac) = hmac::Hmac::<sha1::Sha1>::new_from_slice(&salt) else {
        return false;
    };
    mac.update(written.as_bytes());
    mac.verify_slice(&hash).is_ok()
}

#[cfg(test)]
mod tests {
    use data_encoding::BASE64;
    use hmac::{KeyInit, Mac};
    use russh::keys::ssh_key::PrivateKey;
    use russh::keys::ssh_key::private::{Ed25519Keypair, KeypairData};

    use super::*;

    fn key(seed: u8) -> PublicKey {
        let pair = Ed25519Keypair::from_seed(&[seed; 32]);
        PrivateKey::new(KeypairData::from(pair), "")
            .unwrap()
            .public_key()
            .clone()
    }

    /// The `type base64` part of `key`'s OpenSSH line.
    fn line_of(key: &PublicKey) -> String {
        key.to_openssh().unwrap().trim().to_owned()
    }

    fn hashed(host: &str, salt: &[u8]) -> String {
        let mut mac = hmac::Hmac::<sha1::Sha1>::new_from_slice(salt).unwrap();
        mac.update(host.as_bytes());
        let hash = mac.finalize().into_bytes();
        format!("|1|{}|{}", BASE64.encode(salt), BASE64.encode(&hash))
    }

    fn known_hosts_file(text: &str) -> (tempfile::TempDir, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("known_hosts");
        std::fs::write(&path, text).unwrap();
        (d, path)
    }

    #[test]
    fn known_hosts_reads_names_ports_hashes_and_wildcards() {
        let (a, b, c, d, e) = (key(1), key(2), key(3), key(4), key(5));
        let text = format!(
            "# a comment\n\
             server.example.com,10.0.0.5 {}\n\
             [build.example.com]:2201 {} build key\n\
             {} {}\n\
             *.lan,!secret.lan {}\n\
             @cert-authority *.example.com {}\n",
            line_of(&a),
            line_of(&b),
            hashed("hidden.example.com", b"0123456789abcdefghij"),
            line_of(&c),
            line_of(&d),
            line_of(&e),
        );
        let (_dir, path) = known_hosts_file(&text);
        let keys = HostKeys::new(vec![path], BTreeMap::new());
        assert_eq!(
            keys.check("server.example.com", 22, &a),
            HostKeyCheck::Known
        );
        assert_eq!(keys.check("10.0.0.5", 22, &a), HostKeyCheck::Known);
        // A port that isn't 22 is written [host]:port, and only that port matches.
        assert_eq!(
            keys.check("build.example.com", 2201, &b),
            HostKeyCheck::Known
        );
        assert_eq!(
            keys.check("build.example.com", 22, &b),
            HostKeyCheck::New(fingerprint(&b))
        );
        // A hashed name matches the host it hides.
        assert_eq!(
            keys.check("hidden.example.com", 22, &c),
            HostKeyCheck::Known
        );
        assert_eq!(keys.check("box.lan", 22, &d), HostKeyCheck::Known);
        assert_eq!(
            keys.check("secret.lan", 22, &d),
            HostKeyCheck::New(fingerprint(&d))
        );
        // A certificate authority's key isn't a host key.
        assert_eq!(
            keys.check("git.example.com", 22, &e),
            HostKeyCheck::New(fingerprint(&e))
        );
    }

    #[test]
    fn a_different_key_of_the_same_type_is_changed_with_both_fingerprints() {
        let (old, new) = (key(1), key(2));
        let (_dir, path) = known_hosts_file(&format!("server.example.com {}\n", line_of(&old)));
        let keys = HostKeys::new(vec![path], BTreeMap::new());
        assert_eq!(
            keys.check("server.example.com", 22, &new),
            HostKeyCheck::Changed {
                old: described(&old),
                new: described(&new),
            }
        );
        // A revoked key never passes, and is called revoked: no old key to forget.
        let (_dir2, revoked) = known_hosts_file(&format!("@revoked * {}\n", line_of(&new)));
        let keys = HostKeys::new(vec![revoked], BTreeMap::new());
        assert_eq!(
            keys.check("any.example.com", 22, &new),
            HostKeyCheck::Revoked(described(&new))
        );
    }

    #[test]
    fn a_revoked_key_is_refused_even_right_after_forget_the_old_key() {
        // Review A-M6: Forget set known_hosts aside, @revoked lines too, so the revoked key
        // was offered as new, trusted, and saved.
        let (old, revoked) = (key(1), key(2));
        let text = format!(
            "server.example.com {}\n@revoked server.example.com {}\n",
            line_of(&old),
            line_of(&revoked)
        );
        let (_dir, path) = known_hosts_file(&text);
        let mut keys = HostKeys::new(vec![path], BTreeMap::new());
        assert!(keys.forget("server.example.com", 22));
        assert_eq!(
            keys.check("server.example.com", 22, &revoked),
            HostKeyCheck::Revoked(described(&revoked))
        );
        // Another key is new, as forgetting means.
        assert_eq!(
            keys.check("server.example.com", 22, &key(3)),
            HostKeyCheck::New(fingerprint(&key(3)))
        );
    }

    #[test]
    fn pinned_keys_are_known_and_pinning_writes_the_ssh_keys_entry() {
        let (a, b) = (key(1), key(2));
        let mut keys = HostKeys::new(Vec::new(), BTreeMap::new());
        assert_eq!(
            keys.check("server.example.com", 2222, &a),
            HostKeyCheck::New(fingerprint(&a))
        );
        let (name, value) = keys.pin("server.example.com", 2222, &a);
        assert_eq!(name, "server.example.com:2222");
        assert_eq!(value, format!("{} {}", line_of(&a), fingerprint(&a)));
        assert!(value.contains(" SHA256:"), "{value}");
        assert_eq!(keys.pinned()[&name], value);
        assert_eq!(
            keys.check("server.example.com", 2222, &a),
            HostKeyCheck::Known
        );
        assert_eq!(
            keys.check("server.example.com", 2222, &b),
            HostKeyCheck::Changed {
                old: described(&a),
                new: described(&b),
            }
        );
        // Read back from state.toml, the entry still works.
        let reread = HostKeys::new(Vec::new(), keys.pinned().clone());
        assert_eq!(
            reread.check("SERVER.example.com", 2222, &a),
            HostKeyCheck::Known
        );
        assert!(keys.forget("server.example.com", 2222));
        assert!(!keys.forget("server.example.com", 2222));
        assert_eq!(
            keys.check("server.example.com", 2222, &b),
            HostKeyCheck::New(fingerprint(&b))
        );
    }

    #[test]
    fn a_fingerprint_reads_as_openssh_prints_it() {
        let print = fingerprint(&key(1)).0;
        assert!(print.starts_with("SHA256:"), "{print}");
        assert!(!print.ends_with('='), "unpadded: {print}");
        assert_eq!(print.len(), "SHA256:".len() + 43);
    }
}
