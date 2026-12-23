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
fn read_problem_clears_when_the_same_text_comes_back() {
    let good = "[look]\ntheme = \"light\"\n";
    let h = Harness::start(Some(good));
    // PowerShell 5.1's `>` saves UTF-16.
    let mut utf16 = vec![0xFF, 0xFE];
    for unit in good.encode_utf16() {
        utf16.extend(unit.to_le_bytes());
    }
    std::fs::write(h.config_path(), utf16).unwrap();
    match h.next() {
        SettingsEvent::Problem(p) => assert!(p.message.contains("UTF-8"), "{}", p.message),
        other => panic!("expected Problem, got {other:?}"),
    }
    std::fs::write(h.config_path(), good).unwrap();
    assert!(matches!(h.next(), SettingsEvent::ProblemCleared));
    assert!(h.settings.problems().is_empty());
}

#[test]
fn misspelt_key_is_a_note_not_a_problem() {
    let h = Harness::start(Some("[look]\nthme = \"light\"\n"));
    assert!(h.settings.problems().is_empty());
    let notes = h.settings.notes();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(notes[0].line, 2);
    // A note never blocks saving.
    h.settings
        .set_config("look.theme", toml_edit::value("light"))
        .unwrap();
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
