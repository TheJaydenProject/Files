use std::path::Path;
use std::sync::{Arc, Weak, mpsc};
use std::time::Duration;

use notify::{RecommendedWatcher, RecursiveMode, Watcher};

use crate::settings::{Settings, SettingsEvent};

/// Editors save in several steps; wait for this much quiet before reloading (DESIGN 10).
const DEBOUNCE: Duration = Duration::from_millis(300);

/// Keeps the folder watch running; dropping it stops the watch and its thread.
pub struct WatchGuard {
    _watcher: RecommendedWatcher,
}

impl Settings {
    /// Watches the data folder and calls `on_event` with what each settled change to
    /// `config.toml` means. Creates the folder if it doesn't exist yet.
    pub fn watch(
        self: &Arc<Self>,
        on_event: impl Fn(SettingsEvent) + Send + 'static,
    ) -> notify::Result<WatchGuard> {
        let root = self.dir().root().to_owned();
        std::fs::create_dir_all(&root).map_err(notify::Error::io)?;
        let (tx, rx) = mpsc::channel::<()>();
        let mut watcher =
            notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
                if let Ok(event) = res
                    && event.paths.iter().any(|p| is_config_file(p))
                {
                    let _ = tx.send(());
                }
            })?;
        watcher.watch(&root, RecursiveMode::NonRecursive)?;
        let settings = Arc::downgrade(self);
        std::thread::Builder::new()
            .name("settings-watch".into())
            .spawn(move || reload_on_change(&settings, &rx, &on_event))
            .map_err(notify::Error::io)?;
        Ok(WatchGuard { _watcher: watcher })
    }
}

fn is_config_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("config.toml"))
}

/// Runs until the watcher (and with it the sender) is dropped.
fn reload_on_change(
    settings: &Weak<Settings>,
    changes: &mpsc::Receiver<()>,
    on_event: &dyn Fn(SettingsEvent),
) {
    while changes.recv().is_ok() {
        loop {
            match changes.recv_timeout(DEBOUNCE) {
                Ok(()) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => break,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
        let Some(settings) = settings.upgrade() else {
            return;
        };
        for event in settings.reload() {
            on_event(event);
        }
    }
}
