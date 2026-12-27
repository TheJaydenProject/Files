//! Windows menu entries pinned into Files' row menu (DESIGN 8.2 `[[context_menu.pinned]]`,
//! B-9): one slower than `[context_menu] timeout_ms` is reported, never silently dropped.

use std::collections::HashSet;
use std::io;
use std::time::{Duration, Instant};

/// A Windows menu entry pinned into Files' row menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pinned {
    pub verb: String,
    pub title: String,
}

/// The pinned entries already reported as slow, so each is reported once.
#[derive(Debug, Default)]
pub struct SlowEntries {
    reported: HashSet<String>,
}

impl SlowEntries {
    /// Runs `pinned` through `run`, timing it, to the end however long it takes: the
    /// first time it takes longer than `timeout`, the words say which and how long, so a
    /// slow entry is never dropped without a word.
    pub fn run(
        &mut self,
        pinned: &Pinned,
        timeout: Duration,
        run: impl FnOnce() -> io::Result<()>,
    ) -> (io::Result<()>, Option<String>) {
        let started = Instant::now();
        let ran = run();
        let elapsed = started.elapsed();
        let report = (elapsed > timeout && self.reported.insert(pinned.verb.clone()))
            .then(|| format!("“{}” took {} to answer.", pinned.title, took(elapsed)));
        (ran, report)
    }
}

/// "740 ms", "1.2 s".
fn took(elapsed: Duration) -> String {
    let ms = elapsed.as_millis();
    if ms < 1000 {
        format!("{ms} ms")
    } else {
        format!("{:.1} s", elapsed.as_secs_f64())
    }
}
#[cfg(test)]
mod tests {
    use std::thread::sleep;
    use std::time::Duration;

    use super::*;

    #[test]
    fn slow_pinned_entry_is_reported_not_dropped_silently() {
        let mut slow = SlowEntries::default();
        let scan = Pinned {
            verb: "scan".to_owned(),
            title: "Scan with Defender".to_owned(),
        };
        let limit = Duration::from_millis(50);
        let (ran, report) = slow.run(&scan, limit, || {
            sleep(Duration::from_millis(120));
            Ok(())
        });
        assert!(ran.is_ok(), "it still ran");
        let report = report.expect("a slow entry is reported");
        assert!(report.starts_with("“Scan with Defender” took "), "{report}");
        assert!(report.ends_with(" ms to answer."), "{report}");
        let (_, again) = slow.run(&scan, limit, || {
            sleep(Duration::from_millis(120));
            Ok(())
        });
        assert_eq!(again, None, "reported once");
        let open = Pinned {
            verb: "open".to_owned(),
            title: "Open".to_owned(),
        };
        assert_eq!(slow.run(&open, limit, || Ok(())).1, None);
    }

    #[test]
    fn a_wait_reads_in_milliseconds_then_seconds() {
        assert_eq!(took(Duration::from_millis(740)), "740 ms");
        assert_eq!(took(Duration::from_millis(1240)), "1.2 s");
    }
}
