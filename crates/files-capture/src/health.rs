//! Main's watch on the resident helper (DESIGN §7.3, §10): a ping every 10 s; three in a
//! row unanswered and main restarts it.

use std::time::Duration;

/// How often main pings the helper.
pub const PING_EVERY: Duration = Duration::from_secs(10);
/// Pings unanswered in a row before a restart.
const MISSES_ALLOWED: u32 = 3;

/// What main does when a ping is due.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Beat {
    Ping,
    Restart,
}

/// How many pings in a row the helper has left unanswered.
#[derive(Debug, Default)]
pub struct Health {
    unanswered: u32,
}

impl Health {
    /// A ping is due: Ping, or Restart once three pings in a row went unanswered.
    pub fn beat(&mut self) -> Beat {
        if self.unanswered >= MISSES_ALLOWED {
            self.unanswered = 0;
            return Beat::Restart;
        }
        self.unanswered += 1;
        Beat::Ping
    }

    /// The helper answered.
    pub fn pong(&mut self) {
        self.unanswered = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missed_pings_trigger_a_restart() {
        // Each beat stands for one PING_EVERY on main's clock.
        let mut health = Health::default();
        let beats: Vec<Beat> = (0..4).map(|_| health.beat()).collect();
        assert_eq!(
            beats,
            [Beat::Ping, Beat::Ping, Beat::Ping, Beat::Restart],
            "three pings unanswered, then one restart"
        );
        assert_eq!(health.beat(), Beat::Ping, "the new helper gets pinged");
        let mut answered = Health::default();
        for _ in 0..10 {
            assert_eq!(answered.beat(), Beat::Ping);
            answered.pong();
        }
    }
}
