//! The PCs this one knows (DESIGN 7.9, 8.3 `[[link.peer]]`): each by its public key, with
//! the name it gave and whether it may see and drive this PC without being asked. The
//! app reads and writes state.toml; this holds the list and its rules.

use crate::identity::{fingerprint_of, id_of};

/// Whether a known PC is asked before it sees and drives this one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Allowed {
    /// Asked again each time.
    Once,
    /// Never asked again ("Always" in the consent question).
    Always,
}

impl Allowed {
    /// As state.toml writes it.
    pub fn name(self) -> &'static str {
        match self {
            Allowed::Once => "once",
            Allowed::Always => "always",
        }
    }

    pub fn named(name: &str) -> Option<Allowed> {
        [Allowed::Once, Allowed::Always]
            .into_iter()
            .find(|allowed| allowed.name() == name)
    }
}

/// A known PC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    /// Its Link id, from its key.
    pub id: String,
    /// The name it gave (its `hello`).
    pub name: String,
    pub public_key: [u8; 32],
    pub allowed: Allowed,
    /// When it was last connected, in ms since 1970.
    pub last_seen_ms: Option<i64>,
}

impl Peer {
    pub fn new(
        public_key: [u8; 32],
        name: &str,
        allowed: Allowed,
        last_seen_ms: Option<i64>,
    ) -> Peer {
        Peer {
            id: id_of(&public_key),
            name: name.to_owned(),
            public_key,
            allowed,
            last_seen_ms,
        }
    }

    pub fn fingerprint(&self) -> String {
        fingerprint_of(&self.public_key)
    }
}

/// The known PCs, in the order they were first pinned.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Peers {
    list: Vec<Peer>,
}

impl Peers {
    pub fn new(list: Vec<Peer>) -> Peers {
        Peers { list }
    }

    pub fn list(&self) -> &[Peer] {
        &self.list
    }

    pub fn find(&self, public_key: &[u8; 32]) -> Option<&Peer> {
        self.list.iter().find(|p| &p.public_key == public_key)
    }

    /// Whether `public_key` may see and drive this PC without being asked.
    pub fn allows(&self, public_key: &[u8; 32]) -> bool {
        self.find(public_key)
            .is_some_and(|p| p.allowed == Allowed::Always)
    }

    /// Adds `peer`, or replaces the entry with its key (keeping its place).
    pub fn pin(&mut self, peer: Peer) {
        match self
            .list
            .iter_mut()
            .find(|p| p.public_key == peer.public_key)
        {
            Some(known) => *known = peer,
            None => self.list.push(peer),
        }
    }

    /// Notes that `public_key` connected at `now_ms`.
    pub fn seen(&mut self, public_key: &[u8; 32], now_ms: i64) {
        if let Some(known) = self.list.iter_mut().find(|p| &p.public_key == public_key) {
            known.last_seen_ms = Some(now_ms);
        }
    }

    /// Forgets the PC with `id`; false when there was none.
    pub fn forget(&mut self, id: &str) -> bool {
        let before = self.list.len();
        self.list.retain(|p| p.id != id);
        self.list.len() != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::Identity;

    #[test]
    fn peers_pin_find_and_forget() {
        let office = Identity::from_seed([1; 32]);
        let laptop = Identity::from_seed([2; 32]);
        let mut peers = Peers::default();
        assert!(peers.find(&office.public_key()).is_none());
        assert!(!peers.allows(&office.public_key()));
        peers.pin(Peer::new(
            office.public_key(),
            "office-pc",
            Allowed::Always,
            Some(1_000),
        ));
        assert!(peers.allows(&office.public_key()));
        let found = peers.find(&office.public_key()).unwrap();
        assert_eq!(found.id, office.id());
        assert_eq!(found.fingerprint(), office.fingerprint());
        // Pinned again: its name and time change, and it isn't listed twice.
        peers.pin(Peer::new(
            office.public_key(),
            "office",
            Allowed::Always,
            Some(2_000),
        ));
        assert_eq!(peers.list().len(), 1);
        assert_eq!(peers.list()[0].name, "office");
        assert_eq!(peers.list()[0].last_seen_ms, Some(2_000));
        // Known but allowed once: asked again next time.
        peers.pin(Peer::new(
            laptop.public_key(),
            "laptop",
            Allowed::Once,
            None,
        ));
        assert!(!peers.allows(&laptop.public_key()));
        peers.seen(&laptop.public_key(), 3_000);
        assert_eq!(
            peers.find(&laptop.public_key()).unwrap().last_seen_ms,
            Some(3_000)
        );
        assert!(peers.forget(&office.id()));
        assert!(!peers.allows(&office.public_key()));
        assert!(!peers.forget(&office.id()), "gone already");
    }

    #[test]
    fn allowed_reads_as_state_toml_writes_it() {
        assert_eq!(Allowed::Always.name(), "always");
        assert_eq!(Allowed::Once.name(), "once");
        assert_eq!(Allowed::named("always"), Some(Allowed::Always));
        assert_eq!(Allowed::named("once"), Some(Allowed::Once));
        assert_eq!(Allowed::named("sometimes"), None);
    }
}
