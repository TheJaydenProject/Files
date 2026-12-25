//! Coalesced saves: something that changes many times a second (a split being dragged,
//! a window being moved) is written at most once per interval, the latest value wins,
//! and `flush` writes what is pending at once (when Files exits).

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

pub struct Coalescer<T> {
    shared: Arc<Shared<T>>,
}

struct Shared<T> {
    interval: Duration,
    pending: Mutex<Pending<T>>,
    /// The number of the last value written; held while writing, so two writes never
    /// overlap and an older value never lands after a newer one.
    written: Mutex<u64>,
    write: Box<dyn Fn(&T) + Send + Sync>,
}

struct Pending<T> {
    value: Option<(u64, T)>,
    count: u64,
    is_timing: bool,
}

impl<T: Send + 'static> Coalescer<T> {
    pub fn new(interval: Duration, write: impl Fn(&T) + Send + Sync + 'static) -> Self {
        Self {
            shared: Arc::new(Shared {
                interval,
                pending: Mutex::new(Pending {
                    value: None,
                    count: 0,
                    is_timing: false,
                }),
                written: Mutex::new(0),
                write: Box::new(write),
            }),
        }
    }

    pub fn save(&self, value: T) {
        let mut pending = lock(&self.shared.pending);
        pending.count += 1;
        pending.value = Some((pending.count, value));
        if pending.is_timing {
            return;
        }
        pending.is_timing = true;
        drop(pending);
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            std::thread::sleep(shared.interval);
            let next = {
                let mut pending = lock(&shared.pending);
                pending.is_timing = false;
                pending.value.take()
            };
            shared.write_newer(next);
        });
    }

    pub fn flush(&self) {
        let next = lock(&self.shared.pending).value.take();
        self.shared.write_newer(next);
    }
}

impl<T> Shared<T> {
    fn write_newer(&self, next: Option<(u64, T)>) {
        let Some((number, value)) = next else {
            return;
        };
        let mut written = lock(&self.written);
        if number > *written {
            (self.write)(&value);
            *written = number;
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use super::*;

    /// A coalescer whose writes land in a list.
    fn coalescer(interval: Duration) -> (Coalescer<f64>, Arc<Mutex<Vec<f64>>>) {
        let written = Arc::new(Mutex::new(Vec::new()));
        let sink = written.clone();
        let c = Coalescer::new(interval, move |v: &f64| sink.lock().unwrap().push(*v));
        (c, written)
    }

    #[test]
    fn saves_before_a_write_coalesce_into_the_latest() {
        let (c, written) = coalescer(Duration::from_secs(60));
        c.save(0.2);
        c.save(0.3);
        c.flush();
        assert_eq!(*written.lock().unwrap(), [0.3]);
    }

    #[test]
    fn the_timer_writes_without_a_flush() {
        let (c, written) = coalescer(Duration::from_millis(20));
        c.save(0.5);
        let deadline = Instant::now() + Duration::from_secs(2);
        while written.lock().unwrap().is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(*written.lock().unwrap(), [0.5]);
    }

    #[test]
    fn flush_with_nothing_pending_writes_nothing() {
        let (c, written) = coalescer(Duration::from_secs(60));
        c.flush();
        c.save(0.4);
        c.flush();
        c.flush();
        assert_eq!(*written.lock().unwrap(), [0.4]);
    }
}
