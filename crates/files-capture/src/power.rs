//! Keep awake (DESIGN Part II, Link: the tray's "Keep awake (off / until turned off)",
//! `awake.hours`, `awake.with_server`). The helper holds it, since it runs while Files is
//! closed; the power request itself is files_win::KeepAwake.

use std::time::{Duration, Instant};

/// The tray's Keep awake.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KeepAwakeChoice {
    #[default]
    Off,
    /// On until this moment; None: until turned off.
    Until(Option<Instant>),
}

impl KeepAwakeChoice {
    /// Keep awake turned on at `now`, lasting `hours` (`awake.hours`); 0: until turned off.
    pub fn on(hours: u32, now: Instant) -> KeepAwakeChoice {
        let lasts = Duration::from_secs(u64::from(hours) * 3600);
        KeepAwakeChoice::Until((hours > 0).then(|| now + lasts))
    }

    /// Whether it still holds at `now`.
    pub fn holds(self, now: Instant) -> bool {
        match self {
            KeepAwakeChoice::Off => false,
            KeepAwakeChoice::Until(None) => true,
            KeepAwakeChoice::Until(Some(end)) => now < end,
        }
    }

    /// When its hours are over, if they ever are.
    pub fn ends_at(self) -> Option<Instant> {
        match self {
            KeepAwakeChoice::Until(end) => end,
            KeepAwakeChoice::Off => None,
        }
    }
}

/// Whether this PC is kept awake at `now`: the tray's choice while it holds, or server mode
/// running with `awake.with_server`.
pub fn keeps_awake(
    choice: KeepAwakeChoice,
    now: Instant,
    serve_runs: bool,
    with_server: bool,
) -> bool {
    choice.holds(now) || (serve_runs && with_server)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    const HOUR: Duration = Duration::from_secs(3600);

    #[test]
    fn keep_awake_lasts_its_hours_then_lets_go() {
        let now = Instant::now();
        let forever = KeepAwakeChoice::on(0, now);
        assert!(forever.holds(now + HOUR * 24 * 30), "until turned off");
        assert_eq!(forever.ends_at(), None);
        let three = KeepAwakeChoice::on(3, now);
        assert!(three.holds(now + HOUR * 3 - Duration::from_secs(1)));
        assert!(!three.holds(now + HOUR * 3), "its hours are over");
        assert_eq!(three.ends_at(), Some(now + HOUR * 3));
        assert!(!KeepAwakeChoice::Off.holds(now));
    }

    #[test]
    fn server_mode_keeps_this_pc_awake_only_when_asked() {
        let now = Instant::now();
        let off = KeepAwakeChoice::Off;
        assert!(!keeps_awake(off, now, true, false), "server mode alone");
        assert!(keeps_awake(off, now, true, true), "awake.with_server");
        assert!(
            !keeps_awake(off, now, false, true),
            "server mode isn't running"
        );
        assert!(keeps_awake(KeepAwakeChoice::on(0, now), now, false, false));
        assert!(!keeps_awake(
            KeepAwakeChoice::on(1, now),
            now + HOUR,
            false,
            false
        ));
    }
}
