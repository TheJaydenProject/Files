//! The window layout (DESIGN 8.3): the panes, their tabs and the split, kept in
//! `state.toml`. The UI owns the layout; Rust loads it once and saves what it is sent.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use files_core::IpcError;
use files_settings::{FrameState, PaneState, State};
use serde::{Deserialize, Serialize};

use crate::AppState;

/// While the layout keeps changing (a split being dragged), `state.toml` is written at
/// most once per this long.
pub const SAVE_EVERY: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct LayoutDto {
    pub frame: FrameState,
    /// Empty when no layout was saved yet: the UI opens two panes at home.
    pub panes: Vec<PaneState>,
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct LayoutSaveRequest {
    pub layout: LayoutDto,
}

/// Coalesces saves: the first change starts a timer, later changes replace what it will
/// write, and `flush` writes at once (when Files exits).
pub struct LayoutSaver {
    shared: Arc<Shared>,
}

struct Shared {
    interval: Duration,
    pending: Mutex<Pending>,
    /// The number of the last layout written; held while writing, so two writes never
    /// overlap and an older layout never lands after a newer one.
    written: Mutex<u64>,
    write: Box<dyn Fn(&LayoutDto) + Send + Sync>,
}

#[derive(Default)]
struct Pending {
    layout: Option<(u64, LayoutDto)>,
    count: u64,
    is_timing: bool,
}

impl LayoutSaver {
    pub fn new(interval: Duration, write: impl Fn(&LayoutDto) + Send + Sync + 'static) -> Self {
        Self {
            shared: Arc::new(Shared {
                interval,
                pending: Mutex::new(Pending::default()),
                written: Mutex::new(0),
                write: Box::new(write),
            }),
        }
    }

    pub fn save(&self, layout: LayoutDto) {
        let mut pending = lock(&self.shared.pending);
        pending.count += 1;
        pending.layout = Some((pending.count, layout));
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
                pending.layout.take()
            };
            shared.write_newer(next);
        });
    }

    pub fn flush(&self) {
        let next = lock(&self.shared.pending).layout.take();
        self.shared.write_newer(next);
    }
}

impl Shared {
    fn write_newer(&self, next: Option<(u64, LayoutDto)>) {
        let Some((number, layout)) = next else {
            return;
        };
        let mut written = lock(&self.written);
        if number > *written {
            (self.write)(&layout);
            *written = number;
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

// async: off the window's main thread, which only dispatches (DESIGN 6.1); this reads disk.
#[tauri::command(async)]
pub fn layout_get(state: tauri::State<'_, AppState>) -> Result<LayoutDto, IpcError> {
    let (saved, problem) = State::load(state.settings.dir());
    if let Some(problem) = problem {
        tracing::warn!(%problem, "state.toml can't be read; opening the default layout");
    }
    Ok(LayoutDto {
        frame: saved.frame,
        panes: saved.panes,
    })
}

#[tauri::command(async)]
pub fn layout_save(
    state: tauri::State<'_, AppState>,
    request: LayoutSaveRequest,
) -> Result<(), IpcError> {
    state.layout.save(request.layout);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use files_settings::FrameState;

    use super::*;

    fn layout(split: f64) -> LayoutDto {
        LayoutDto {
            frame: FrameState { source: 0, split },
            panes: Vec::new(),
        }
    }

    /// A saver whose writes land in a list of the splits it wrote.
    fn saver(interval: Duration) -> (LayoutSaver, Arc<Mutex<Vec<f64>>>) {
        let written = Arc::new(Mutex::new(Vec::new()));
        let sink = written.clone();
        let saver = LayoutSaver::new(interval, move |l: &LayoutDto| {
            sink.lock().unwrap().push(l.frame.split);
        });
        (saver, written)
    }

    #[test]
    fn saves_before_a_write_coalesce_into_the_latest() {
        let (saver, written) = saver(Duration::from_secs(60));
        saver.save(layout(0.2));
        saver.save(layout(0.3));
        saver.flush();
        assert_eq!(*written.lock().unwrap(), [0.3]);
    }

    #[test]
    fn the_timer_writes_without_a_flush() {
        let (saver, written) = saver(Duration::from_millis(20));
        saver.save(layout(0.5));
        let deadline = Instant::now() + Duration::from_secs(2);
        while written.lock().unwrap().is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(*written.lock().unwrap(), [0.5]);
    }

    #[test]
    fn flush_with_nothing_pending_writes_nothing() {
        let (saver, written) = saver(Duration::from_secs(60));
        saver.flush();
        saver.save(layout(0.4));
        saver.flush();
        saver.flush();
        assert_eq!(*written.lock().unwrap(), [0.4]);
    }
}
