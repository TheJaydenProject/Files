use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use files_settings::{
    Config, DataDir, DateStyle, Favourite, KeyBinding, Settings, State, Theme, TomlStore,
};
use tempfile::TempDir;

fn file(d: &TempDir, text: &str) -> PathBuf {
    let p = d.path().join("config.toml");
    std::fs::write(&p, text).unwrap();
    p
}

#[test]
fn missing_file_gives_defaults() {
    let d = tempfile::tempdir().unwrap();
    let c: Config = TomlStore::open(&d.path().join("config.toml"))
        .unwrap()
        .typed()
        .unwrap();
    assert_eq!((c.look.theme, c.look.scale), (Theme::Dark, 1.0));
}

#[test]
fn folders_defaults_match_design_and_load_back() {
    let d = tempfile::tempdir().unwrap();
    let f = Config::default().folders;
    assert_eq!(
        (
            f.hidden,
            f.system,
            f.other_pane,
            f.sizes,
            f.dates,
            f.up_on_double_click
        ),
        (false, false, true, 1024, DateStyle::Relative, false)
    );
    let text = "[folders]\nhidden = true\nsizes = 1000\ndates = \"date\"\n";
    let c: Config = TomlStore::open(&file(&d, text)).unwrap().typed().unwrap();
    assert_eq!(
        (c.folders.hidden, c.folders.sizes, c.folders.dates),
        (true, 1000, DateStyle::Date)
    );
}

#[test]
fn a_new_config_file_names_its_schema_on_its_first_line() {
    let d = tempfile::tempdir().unwrap();
    let settings = Settings::load(DataDir::at(d.path()));
    settings
        .set_config("look.theme", toml_edit::value("light"))
        .unwrap();
    let text = std::fs::read_to_string(d.path().join("config.toml")).unwrap();
    let first = text.lines().next().unwrap_or_default();
    assert_eq!(first, format!("#:schema {}", files_settings::SCHEMA_URL));
    assert_eq!(settings.config().look.theme, Theme::Light);
    // The next save keeps it, once.
    settings
        .set_config("look.scale", toml_edit::value(1.25))
        .unwrap();
    let text = std::fs::read_to_string(d.path().join("config.toml")).unwrap();
    assert_eq!(text.matches("#:schema").count(), 1, "{text}");
    // A file the person wrote is left as written: no line is added to it.
    let mine = tempfile::tempdir().unwrap();
    file(&mine, "# mine\n[look]\ntheme = \"dark\"\n");
    let settings = Settings::load(DataDir::at(mine.path()));
    settings
        .set_config("look.theme", toml_edit::value("light"))
        .unwrap();
    let text = std::fs::read_to_string(mine.path().join("config.toml")).unwrap();
    assert!(!text.contains("#:schema"), "{text}");
    assert!(text.starts_with("# mine\n"), "{text}");
}

#[test]
fn favourites_are_written_as_design_shows_and_load_back() {
    let d = tempfile::tempdir().unwrap();
    let settings = Settings::load(DataDir::at(d.path()));
    assert!(
        settings.config().window.favourites,
        "the bar shows by default"
    );
    let list = vec![
        Favourite {
            name: "src".into(),
            place: r"C:\src".into(),
        },
        Favourite {
            name: "gone".into(),
            place: r"C:\no-longer-there".into(),
        },
    ];
    let config = settings.set_favourites(&list).unwrap();
    assert_eq!(config.favourites, list);
    let text = std::fs::read_to_string(d.path().join("config.toml")).unwrap();
    assert!(
        text.contains("[[favourite]]") && text.contains("name = \"src\""),
        "{text}"
    );
    let emptied = settings.set_favourites(&[]).unwrap();
    assert!(emptied.favourites.is_empty());
}

#[test]
fn connections_are_written_as_connection_tables_without_blank_fields() {
    let d = tempfile::tempdir().unwrap();
    let settings = Settings::load(DataDir::at(d.path()));
    let mut options = std::collections::BTreeMap::new();
    options.insert("compression".to_owned(), "yes".to_owned());
    let list = vec![
        files_settings::ConnectionConfig {
            id: "home".into(),
            kind: "ssh".into(),
            name: "Home".into(),
            host: "server.example.com".into(),
            user: "me".into(),
            port: Some(2222),
            path: None,
            options,
        },
        files_settings::ConnectionConfig {
            id: "dav".into(),
            kind: "webdav".into(),
            name: "Files".into(),
            host: "https://dav.example.com".into(),
            user: String::new(),
            port: None,
            path: Some("/docs".into()),
            options: std::collections::BTreeMap::new(),
        },
    ];
    for entry in &list {
        settings.save_connection(entry).unwrap();
    }
    assert_eq!(settings.config().connections, list);
    let text = std::fs::read_to_string(d.path().join("config.toml")).unwrap();
    assert!(text.contains("[[connection]]"), "{text}");
    assert!(text.contains("port = 2222"), "{text}");
    // What is blank isn't written.
    assert!(!text.contains("user = \"\""), "{text}");
    assert!(!text.contains("options = {}"), "{text}");
    settings.remove_connection("home").unwrap();
    let emptied = settings.remove_connection("dav").unwrap();
    assert!(emptied.connections.is_empty());
}

#[test]
fn one_connection_saves_and_goes_in_place_keeping_the_others_as_written() {
    let d = tempfile::tempdir().unwrap();
    file(
        &d,
        "# my servers\n\
         [[connection]]\n\
         id = \"home\"\n\
         kind = \"ssh\"\n\
         name = \"Home\"\n\
         host = \"box.lan\"\n\
         # the old NAS, keep\n\
         x_note = \"by hand\"\n\
         \n\
         [[connection]]\n\
         id = \"work\"\n\
         kind = \"ssh\"\n\
         # work's own note\n\
         name = \"Work\"\n\
         host = \"work.lan\"\n\
         my_tag = \"blue\"\n\
         options = { password = \"hunter2\" }\n",
    );
    let settings = Settings::load(DataDir::at(d.path()));
    // Home's host changes: only its table is edited, and its unknown key stays.
    let mut home = settings.config().connections[0].clone();
    home.host = "box2.lan".to_owned();
    settings.save_connection(&home).unwrap();
    let text = std::fs::read_to_string(d.path().join("config.toml")).unwrap();
    assert!(text.contains("host = \"box2.lan\""), "{text}");
    assert!(text.contains("x_note = \"by hand\""), "{text}");
    assert!(text.contains("# the old NAS, keep"), "{text}");
    // Work, untouched, keeps its unknown key; its refused option isn't written anew.
    assert!(text.contains("my_tag = \"blue\""), "{text}");
    // A new one goes at the end; removing one takes only that table.
    let mut nas = home.clone();
    nas.id = "nas".to_owned();
    nas.name = "NAS".to_owned();
    settings.save_connection(&nas).unwrap();
    settings.remove_connection("home").unwrap();
    let text = std::fs::read_to_string(d.path().join("config.toml")).unwrap();
    assert!(!text.contains("id = \"home\""), "{text}");
    assert!(text.contains("id = \"nas\""), "{text}");
    // Another entry's comment stays through both edits (a comment written right above an
    // entry is that entry's, and goes with it).
    assert!(text.contains("# work's own note"), "{text}");
    assert!(text.contains("my_tag = \"blue\""), "{text}");
    assert_eq!(
        settings
            .config()
            .connections
            .iter()
            .map(|c| c.id.as_str())
            .collect::<Vec<_>>(),
        ["work", "nas"]
    );
}

#[test]
fn two_settings_change_in_one_save() {
    let d = tempfile::tempdir().unwrap();
    let settings = Settings::load(DataDir::at(d.path()));
    let config = settings
        .set_configs(vec![
            ("folders.hidden", toml_edit::value(true)),
            ("folders.system", toml_edit::value(true)),
        ])
        .unwrap();
    assert!(config.folders.hidden && config.folders.system);
    let text = std::fs::read_to_string(d.path().join("config.toml")).unwrap();
    assert!(
        text.contains("hidden = true") && text.contains("system = true"),
        "{text}"
    );
}

#[test]
fn tree_follow_defaults_on_and_loads_off() {
    let d = tempfile::tempdir().unwrap();
    assert!(Config::default().tree.follow);
    let c: Config = TomlStore::open(&file(&d, "[tree]\nfollow = false\n"))
        .unwrap()
        .typed()
        .unwrap();
    assert!(!c.tree.follow);
}

#[test]
fn strips_utf8_bom() {
    let d = tempfile::tempdir().unwrap();
    let c: Config = TomlStore::open(&file(&d, "\u{feff}[look]\ntheme = \"light\"\n"))
        .unwrap()
        .typed()
        .unwrap();
    assert_eq!(c.look.theme, Theme::Light);
}

#[test]
fn syntax_error_reports_line_and_column() {
    let d = tempfile::tempdir().unwrap();
    let e = TomlStore::open(&file(&d, "[look]\ntheme = = \"light\"\n")).unwrap_err();
    assert_eq!((e.line, e.column), (2, 9));
}

#[test]
fn type_error_reports_line() {
    let d = tempfile::tempdir().unwrap();
    let e = TomlStore::open(&file(&d, "[look]\nscale = \"big\"\n"))
        .unwrap()
        .typed::<Config>()
        .unwrap_err();
    assert_eq!(e.line, 2);
}

#[test]
fn set_keeps_comments_order_and_unknown_keys() {
    let d = tempfile::tempdir().unwrap();
    let p = file(
        &d,
        "# mine\n[look]\ntheme = \"dark\" # keep\n\n[future]\nx = 1\n",
    );
    let mut s = TomlStore::open(&p).unwrap();
    s.set("look.theme", toml_edit::value("light")).unwrap();
    s.save().unwrap();
    let t = std::fs::read_to_string(&p).unwrap();
    assert!(t.starts_with("# mine\n"), "{t}");
    assert!(t.contains("theme = \"light\" # keep"), "{t}");
    assert!(t.contains("[future]\nx = 1"), "{t}");
}

#[test]
fn save_keeps_backup_of_previous_file() {
    let d = tempfile::tempdir().unwrap();
    let p = file(&d, "[look]\ntheme = \"dark\"\n");
    let mut s = TomlStore::open(&p).unwrap();
    s.set("look.theme", toml_edit::value("light")).unwrap();
    s.save().unwrap();
    let backup = std::fs::read_to_string(d.path().join("config.toml.bak")).unwrap();
    assert_eq!(backup, "[look]\ntheme = \"dark\"\n");
}

#[test]
fn save_creates_missing_folder() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("new").join("config.toml");
    let mut s = TomlStore::open(&p).unwrap();
    s.set("look.theme", toml_edit::value("light")).unwrap();
    s.save().unwrap();
    let c: Config = TomlStore::open(&p).unwrap().typed().unwrap();
    assert_eq!(c.look.theme, Theme::Light);
}

#[test]
fn keys_table_accepts_string_and_array() {
    let d = tempfile::tempdir().unwrap();
    let c: Config = TomlStore::open(&file(
        &d,
        "[keys]\n\"ops.duplicate\" = \"Q\"\n\"ops.copy\" = []\n",
    ))
    .unwrap()
    .typed()
    .unwrap();
    assert_eq!(c.keys["ops.duplicate"], KeyBinding::Add("Q".into()));
    assert_eq!(c.keys["ops.copy"], KeyBinding::Replace(vec![]));
}

#[test]
fn interrupted_replace_keeps_the_old_file() {
    // ReplaceFileW stopped between its two renames (a crash, or antivirus holding the
    // new file): only the backup (old text) and the temp file (new text) are left.
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("config.toml");
    std::fs::write(
        d.path().join("config.toml.bak"),
        "# mine\n[look]\ntheme = \"dark\"\nscale = 1.5\n",
    )
    .unwrap();
    std::fs::write(
        d.path().join("config.toml.tmp"),
        "[look]\ntheme = \"light\"\n",
    )
    .unwrap();
    let c: Config = TomlStore::open(&p).unwrap().typed().unwrap();
    assert_eq!(c.look.scale, 1.5);
    for theme in ["light", "dark"] {
        let mut s = TomlStore::open(&p).unwrap();
        s.set("look.theme", toml_edit::value(theme)).unwrap();
        s.save().unwrap();
    }
    let t = std::fs::read_to_string(&p).unwrap();
    assert!(t.starts_with("# mine\n"), "{t}");
    assert!(t.contains("scale = 1.5"), "{t}");
}

#[test]
fn deleting_the_file_resets_to_defaults() {
    // A deleted config.toml with only an old backup beside it is a reset, not damage.
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("config.toml.bak"), "[look]\nscale = 1.5\n").unwrap();
    let c: Config = TomlStore::open(&d.path().join("config.toml"))
        .unwrap()
        .typed()
        .unwrap();
    assert_eq!(c.look.scale, 1.0);
}

#[test]
fn unknown_keys_are_noted_with_their_position() {
    let d = tempfile::tempdir().unwrap();
    let store =
        TomlStore::open(&file(&d, "[look]\nthme = \"light\"\n\n[future]\nx = 1\n")).unwrap();
    let (c, notes) = store.typed_with_notes::<Config>().unwrap();
    assert_eq!(c.look.theme, Theme::Dark, "a misspelt key applies nothing");
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert_eq!((notes[0].line, notes[0].column), (2, 1));
    assert!(
        notes[0].message.contains("look.thme"),
        "{}",
        notes[0].message
    );
    assert_eq!(notes[1].line, 4);
    assert!(notes[1].message.contains("future"), "{}", notes[1].message);
}

#[test]
fn keys_keep_file_order() {
    // DESIGN 7.6: when two of your [keys] lines claim one key, the first in the file wins.
    let d = tempfile::tempdir().unwrap();
    let c: Config = TomlStore::open(&file(
        &d,
        "[keys]\n\"zz.second\" = \"F2\"\n\"aa.third\" = \"F2\"\n\"mm.fourth\" = \"F3\"\n",
    ))
    .unwrap()
    .typed()
    .unwrap();
    let order: Vec<&str> = c.keys.keys().map(String::as_str).collect();
    assert_eq!(order, ["zz.second", "aa.third", "mm.fourth"]);
}

#[test]
fn concurrent_saves_never_tear_the_file() {
    let d = tempfile::tempdir().unwrap();
    let p = file(&d, "[look]\ntheme = \"light\"\n");
    let workers: Vec<_> = [1.5_f64, 2.5]
        .into_iter()
        .map(|scale| {
            let p = p.clone();
            std::thread::spawn(move || {
                for _ in 0..200 {
                    let mut s = TomlStore::open(&p).unwrap();
                    s.set("look.scale", toml_edit::value(scale)).unwrap();
                    s.save().unwrap();
                }
            })
        })
        .collect();
    for w in workers {
        w.join().unwrap();
    }
    let c: Config = TomlStore::open(&p).unwrap().typed().unwrap();
    assert!(c.look.scale == 1.5 || c.look.scale == 2.5);
    // A reader that caught the file mid-replace would have saved a file without this key.
    assert_eq!(c.look.theme, Theme::Light);
}

#[test]
fn open_waits_for_a_save_in_progress() {
    let d = tempfile::tempdir().unwrap();
    let p = file(&d, "[look]\ntheme = \"light\"\n");
    let lock_file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(d.path().join("config.toml.lock"))
        .unwrap();
    let mut lock = fd_lock::RwLock::new(lock_file);
    let guard = lock.write().unwrap();
    // Mid-save, ReplaceFileW has moved the old file away for a moment.
    let aside = d.path().join("config.toml.aside");
    std::fs::rename(&p, &aside).unwrap();
    let reader = {
        let p = p.clone();
        std::thread::spawn(move || TomlStore::open(&p).unwrap().typed::<Config>().unwrap())
    };
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(
        !reader.is_finished(),
        "open must wait for the writer's lock"
    );
    std::fs::rename(&aside, &p).unwrap();
    drop(guard);
    assert_eq!(reader.join().unwrap().look.theme, Theme::Light);
}

/// A section may live in both files (DESIGN 8.2 and 8.3 both have `[window]`); a setting
/// may not.
#[test]
fn no_key_lives_in_both_files() {
    fn key_paths(prefix: &str, v: &toml::Value, out: &mut BTreeSet<String>) {
        if let toml::Value::Table(t) = v {
            for (k, v) in t {
                let p = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                if v.is_table() {
                    key_paths(&p, v, out);
                } else {
                    out.insert(p);
                }
            }
        }
    }
    let mut config = BTreeSet::new();
    key_paths(
        "",
        &toml::Value::try_from(Config::default()).unwrap(),
        &mut config,
    );
    let mut state = BTreeSet::new();
    key_paths(
        "",
        &toml::Value::try_from(State::default()).unwrap(),
        &mut state,
    );
    let shared: Vec<&String> = config.intersection(&state).collect();
    assert_eq!(shared, vec!["version"]);
}

#[test]
fn files_home_overrides_profile() {
    let d = DataDir::resolve_with(|k| match k {
        "FILES_HOME" => Some(r"D:\x".into()),
        "USERPROFILE" => Some(r"C:\Users\u".into()),
        _ => None,
    })
    .unwrap();
    assert_eq!(d.root(), Path::new(r"D:\x"));
    let d = DataDir::resolve_with(|k| (k == "USERPROFILE").then(|| r"C:\Users\u".into())).unwrap();
    assert_eq!(d.config(), Path::new(r"C:\Users\u\.files\config.toml"));
}

#[test]
fn cache_lives_in_local_app_data() {
    let d = DataDir::resolve_with(|k| match k {
        "USERPROFILE" => Some(r"C:\Users\u".into()),
        "LOCALAPPDATA" => Some(r"C:\Users\u\AppData\Local".into()),
        _ => None,
    })
    .unwrap();
    assert_eq!(d.root(), Path::new(r"C:\Users\u\.files"));
    assert_eq!(
        d.cache(),
        Path::new(r"C:\Users\u\AppData\Local\io.github.thejaydenproject.files\cache")
    );
}

#[test]
fn files_home_keeps_the_cache_inside_it() {
    // Test runs and portable setups point FILES_HOME at one folder and expect nothing outside it.
    let d = DataDir::resolve_with(|k| match k {
        "FILES_HOME" => Some(r"D:\x".into()),
        "LOCALAPPDATA" => Some(r"C:\Users\u\AppData\Local".into()),
        _ => None,
    })
    .unwrap();
    assert_eq!(d.cache(), Path::new(r"D:\x\cache"));
}

#[test]
fn two_writers_at_once_keep_both_changes() {
    // Two Files processes (here, two Settings on one folder) saving at the same moment
    // must not drop each other's change.
    let d = tempfile::tempdir().unwrap();
    let writer = |prefix: &'static str| {
        let settings = Settings::load(DataDir::at(d.path()));
        move || {
            for i in 0..40 {
                settings
                    .set_config(
                        &format!("keys.\"{prefix}-{i}\""),
                        toml_edit::value("Ctrl+F1"),
                    )
                    .unwrap();
            }
        }
    };
    std::thread::scope(|s| {
        s.spawn(writer("a"));
        s.spawn(writer("b"));
    });
    let saved: Config = TomlStore::open(&d.path().join("config.toml"))
        .unwrap()
        .typed()
        .unwrap();
    let missing: Vec<String> = ["a", "b"]
        .iter()
        .flat_map(|p| (0..40).map(move |i| format!("{p}-{i}")))
        .filter(|k| !saved.keys.contains_key(k))
        .collect();
    assert!(
        missing.is_empty(),
        "lost {} of 80 changes: {missing:?}",
        missing.len()
    );
}

#[test]
fn a_file_another_program_holds_fails_with_its_io_error() {
    use std::os::windows::fs::OpenOptionsExt;
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("config.toml");
    std::fs::write(&path, "[look]\ntheme = \"dark\"\n").unwrap();
    let settings = Settings::load(DataDir::at(d.path()));
    // An editor that keeps the file open, letting others read it but not replace it.
    let _held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1) // FILE_SHARE_READ
        .open(&path)
        .unwrap();
    match settings.set_config("look.theme", toml_edit::value("light")) {
        Err(files_settings::EditError::Io { error, .. }) => {
            assert!(
                // Sharing or lock violation: what IpcError calls "in use".
                [32, 33].contains(&error.raw_os_error().unwrap_or(0)),
                "{error:?}"
            );
        }
        other => panic!("expected an I/O error, got {other:?}"),
    }
    drop(_held);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "[look]\ntheme = \"dark\"\n"
    );
}

#[test]
fn syntax_slips_are_described_in_plain_words() {
    let cases = [
        (
            "[look]\ntheme = light\n",
            "light needs quotes: write \"light\"",
        ),
        ("[look]\ntheme = \n", "needs a value after ="),
        (
            "[look]\ntheme = \"dark\"\ntheme = \"light\"\n",
            "theme appears twice",
        ),
        ("[look\ntheme = \"dark\"\n", "needs a closing ]"),
        ("[look]\ntheme \"dark\"\n", "needs = and a value"),
        ("[look]\ntheme = \"dark\n", "needs a closing \""),
        ("[folders]\nstart = \"C:\\Users\"\n", "single quotes"),
        (
            "[look]\ntheme = \"dark\" extra\n",
            "one setting on each line",
        ),
    ];
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("config.toml");
    for (text, wanted) in cases {
        std::fs::write(&path, text).unwrap();
        let problem = TomlStore::open(&path).unwrap_err();
        assert!(
            problem.message.contains(wanted),
            "{text:?} gave {:?}",
            problem.message
        );
        assert!(problem.line > 0, "{text:?} lost its position");
    }
}

#[test]
fn relative_files_home_is_made_absolute() {
    // Otherwise the data folder would move with whatever folder Files was started from.
    let d = DataDir::resolve_with(|k| (k == "FILES_HOME").then(|| "rel-home".into())).unwrap();
    assert!(d.root().is_absolute());
    assert_eq!(
        d.root(),
        std::env::current_dir().unwrap().join("rel-home").as_path()
    );
}

#[test]
fn missing_local_app_data_keeps_the_cache_in_the_data_folder() {
    let d = DataDir::resolve_with(|k| (k == "USERPROFILE").then(|| r"C:\Users\u".into())).unwrap();
    assert_eq!(d.cache(), Path::new(r"C:\Users\u\.files\cache"));
}

#[test]
fn set_key_writes_and_reset_removes_the_line() {
    let d = tempfile::tempdir().unwrap();
    let before = "# my settings\n[look]\ntheme = \"light\" # bright\n";
    let path = file(&d, before);
    let settings = Settings::load(DataDir::at(d.path()));
    let added = KeyBinding::Add("Q".into());
    let config = settings.set_key("ops.duplicate", Some(&added)).unwrap();
    assert_eq!(config.keys.get("ops.duplicate"), Some(&added));
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("[keys]\n\"ops.duplicate\" = \"Q\""), "{text}");

    let replaced = KeyBinding::Replace(vec!["Ctrl+D".into(), "Q".into()]);
    settings.set_key("ops.duplicate", Some(&replaced)).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.contains("\"ops.duplicate\" = [\"Ctrl+D\", \"Q\"]"),
        "a second save replaces the line: {text}"
    );

    let config = settings.set_key("ops.duplicate", None).unwrap();
    assert!(config.keys.is_empty());
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("ops.duplicate"), "{text}");
    assert!(
        text.starts_with(before),
        "the rest of the file stays: {text}"
    );
}

#[test]
fn a_key_line_for_an_id_with_odd_characters_is_quoted() {
    let d = tempfile::tempdir().unwrap();
    let settings = Settings::load(DataDir::at(d.path()));
    let config = settings
        .set_key("a \"b\" c", Some(&KeyBinding::Replace(Vec::new())))
        .unwrap();
    assert_eq!(
        config.keys.get("a \"b\" c"),
        Some(&KeyBinding::Replace(Vec::new()))
    );
}
