use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use files_settings::{DataDir, Settings, SettingsEvent, Theme, WatchGuard};
use tempfile::TempDir;

struct Harness {
    _dir: TempDir,
    settings: Arc<Settings>,
    events: mpsc::Receiver<SettingsEvent>,
    _guard: WatchGuard,
}

impl Harness {
    fn start(initial: Option<&str>) -> Harness {
        let dir = tempfile::tempdir().unwrap();
        if let Some(text) = initial {
            std::fs::write(dir.path().join("config.toml"), text).unwrap();
        }
        let settings = Arc::new(Settings::load(DataDir::at(dir.path())));
        let (tx, events) = mpsc::channel();
        let guard = settings
            .watch(move |e| {
                let _ = tx.send(e);
            })
            .unwrap();
        Harness {
            _dir: dir,
            settings,
            events,
            _guard: guard,
        }
    }

    fn config_path(&self) -> PathBuf {
        self.settings.dir().config()
    }

    fn next(&self) -> SettingsEvent {
        self.events.recv_timeout(Duration::from_secs(1)).unwrap()
    }
}

#[test]
fn external_edit_is_picked_up_within_one_second() {
    let h = Harness::start(None);
    std::fs::write(h.config_path(), "[look]\ntheme = \"light\"\n").unwrap();
    match h.next() {
        SettingsEvent::Changed(c) => assert_eq!(c.look.theme, Theme::Light),
        other => panic!("expected Changed, got {other:?}"),
    }
}

#[test]
fn broken_edit_keeps_last_good_and_reports_then_clears() {
    let h = Harness::start(Some("[look]\ntheme = \"light\"\n"));
    std::fs::write(h.config_path(), "[look]\ntheme = \n").unwrap();
    match h.next() {
        SettingsEvent::Problem(p) => assert_eq!(p.line, 2),
        other => panic!("expected Problem, got {other:?}"),
    }
    assert_eq!(h.settings.config().look.theme, Theme::Light);
    assert_eq!(h.settings.problems().len(), 1);

    std::fs::write(h.config_path(), "[look]\ntheme = \"dark\"\n").unwrap();
    assert!(matches!(h.next(), SettingsEvent::ProblemCleared));
    match h.next() {
        SettingsEvent::Changed(c) => assert_eq!(c.look.theme, Theme::Dark),
        other => panic!("expected Changed, got {other:?}"),
    }
    assert!(h.settings.problems().is_empty());
}

#[test]
fn own_save_does_not_echo() {
    let h = Harness::start(None);
    let c = h
        .settings
        .set_config("look.theme", toml_edit::value("light"))
        .unwrap();
    assert_eq!(c.look.theme, Theme::Light);
    let echo = h.events.recv_timeout(Duration::from_millis(600));
    assert!(echo.is_err(), "unexpected event {echo:?}");
}

#[test]
fn refuses_to_save_over_a_broken_file() {
    let h = Harness::start(None);
    let broken = "[look]\ntheme = \n";
    std::fs::write(h.config_path(), broken).unwrap();
    assert!(
        h.settings
            .set_config("look.theme", toml_edit::value("light"))
            .is_err()
    );
    assert_eq!(std::fs::read_to_string(h.config_path()).unwrap(), broken);
}
