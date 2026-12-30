//! The PCs waiting to be reached: one registered socket each, by id, in memory only. Who
//! is online is published to every waiting socket.

use std::collections::HashMap;

use tokio::sync::{mpsc, oneshot, watch};

/// What a waiting socket is handed when another PC asks for it: who, and the two halves
/// of the pipe to that PC's socket.
pub struct Pairing {
    pub with: String,
    pub to_other: mpsc::Sender<Vec<u8>>,
    pub from_other: mpsc::Receiver<Vec<u8>>,
}

struct Waiting {
    pair: oneshot::Sender<Pairing>,
    generation: u64,
}

pub struct Registry {
    waiting: HashMap<String, Waiting>,
    next: u64,
    online: watch::Sender<Vec<String>>,
}

impl Default for Registry {
    fn default() -> Self {
        Registry {
            waiting: HashMap::new(),
            next: 0,
            online: watch::Sender::new(Vec::new()),
        }
    }
}

impl Registry {
    /// `id` waits to be reached through `pair`; an older socket of the same id that
    /// waits is let go (its pairing channel closes). The registration's generation.
    pub fn wait(&mut self, id: &str, pair: oneshot::Sender<Pairing>) -> u64 {
        self.next += 1;
        self.waiting.insert(
            id.to_owned(),
            Waiting {
                pair,
                generation: self.next,
            },
        );
        self.publish();
        self.next
    }

    /// Takes `id`'s waiting socket, so no one else pairs with it.
    pub fn take(&mut self, id: &str) -> Option<oneshot::Sender<Pairing>> {
        let taken = self.waiting.remove(id).map(|w| w.pair);
        if taken.is_some() {
            self.publish();
        }
        taken
    }

    /// `id`'s registration of `generation` ends, unless a newer one waits now.
    pub fn leave(&mut self, id: &str, generation: u64) {
        if self
            .waiting
            .get(id)
            .is_some_and(|w| w.generation == generation)
        {
            self.waiting.remove(id);
            self.publish();
        }
    }

    pub fn subscribe(&self) -> watch::Receiver<Vec<String>> {
        self.online.subscribe()
    }

    fn publish(&self) {
        let mut ids: Vec<String> = self.waiting.keys().cloned().collect();
        ids.sort();
        self.online.send_replace(ids);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_newer_registration_wins_and_online_follows() {
        let mut registry = Registry::default();
        let online = registry.subscribe();
        let (first, mut first_heard) = oneshot::channel();
        let old = registry.wait("abc", first);
        assert_eq!(*online.borrow(), ["abc"]);
        let (second, _second_heard) = oneshot::channel();
        let new = registry.wait("abc", second);
        // The older socket's channel closed: it hangs up.
        assert!(matches!(
            first_heard.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ));
        registry.leave("abc", old);
        assert_eq!(*online.borrow(), ["abc"], "the newer one still waits");
        assert!(registry.take("abc").is_some());
        assert!(online.borrow().is_empty());
        registry.leave("abc", new);
        assert!(registry.take("abc").is_none());
    }
}
