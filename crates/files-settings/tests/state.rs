use files_settings::{
    DataDir, FrameState, PaletteState, PaneState, RecentFolder, RecentState, State, WindowGeometry,
    WindowState, datetime_from_unix_ms, save_layout, save_palette, save_recent, save_window,
    unix_ms_of,
};

fn layout(split: f64, place: &str) -> (FrameState, Vec<PaneState>) {
    let frame = FrameState {
        source: 1,
        split,
        tree: false,
    };
    (frame, vec![PaneState::at(place), PaneState::at(r"D:\")])
}

#[test]
fn state_missing_file_loads_defaults() {
    let d = tempfile::tempdir().unwrap();
    let (state, problem) = State::load(&DataDir::at(d.path()));
    assert_eq!(state, State::default());
    assert!(problem.is_none());
    assert!(
        state.panes.is_empty(),
        "no saved layout means the UI builds its own"
    );
}

#[test]
fn state_saved_layout_loads_back() {
    let d = tempfile::tempdir().unwrap();
    let dir = DataDir::at(d.path());
    let (frame, panes) = layout(0.3, r"C:\Users\u");
    save_layout(&dir, &frame, &panes).unwrap();
    let (state, problem) = State::load(&dir);
    assert!(problem.is_none(), "{problem:?}");
    assert_eq!((state.frame, state.panes), (frame, panes));
    let text = std::fs::read_to_string(dir.state()).unwrap();
    assert!(text.starts_with("version = 1\n"), "{text}");
}

#[test]
fn recents_and_palette_commands_use_design_keys_and_load_back() {
    let d = tempfile::tempdir().unwrap();
    let dir = DataDir::at(d.path());
    let recent = RecentState {
        folders: vec![RecentFolder {
            folder: r"C:\src".into(),
            visits: 42,
            last: datetime_from_unix_ms(1_798_018_260_000),
        }],
    };
    save_recent(&dir, &recent).unwrap();
    let palette = PaletteState {
        commands: vec!["frame.swap-panes".into()],
    };
    save_palette(&dir, &palette).unwrap();
    let text = std::fs::read_to_string(dir.state()).unwrap();
    // DESIGN 8.3's keys; up to 200 folders read better as tables than as one inline line.
    for wanted in [
        "[[recent.folders]]",
        r"folder = 'C:\src'",
        "visits = 42",
        "last = 2026-12-23T09:31:00Z",
        "[palette]",
    ] {
        assert!(text.contains(wanted), "{wanted} in {text}");
    }
    let (state, problem) = State::load(&dir);
    assert!(problem.is_none(), "{problem:?}");
    assert_eq!((state.recent, state.palette), (recent, palette));
}

#[test]
fn times_convert_both_ways() {
    assert_eq!(datetime_from_unix_ms(0).to_string(), "1970-01-01T00:00:00Z");
    let leap_day = 951_782_400_000; // 2000-02-29
    for ms in [0, 1_798_018_260_000, leap_day, 1_798_018_260_999] {
        let back = unix_ms_of(&datetime_from_unix_ms(ms)).unwrap();
        assert_eq!(back, ms - ms % 1000, "whole seconds are kept");
    }
    let written: toml::value::Datetime = "2026-12-23T09:31:00Z".parse().unwrap();
    assert_eq!(unix_ms_of(&written), Some(1_798_018_260_000));
}

#[test]
fn state_from_before_the_tree_shows_the_tree() {
    let d = tempfile::tempdir().unwrap();
    let dir = DataDir::at(d.path());
    std::fs::write(
        dir.state(),
        "version = 1\n[frame]\nsource = 1\nsplit = 0.3\n",
    )
    .unwrap();
    let (state, problem) = State::load(&dir);
    assert!(problem.is_none(), "{problem:?}");
    assert!(state.frame.tree);
}

#[test]
fn state_save_layout_keeps_the_other_sections() {
    let d = tempfile::tempdir().unwrap();
    let dir = DataDir::at(d.path());
    std::fs::write(
        dir.state(),
        "version = 1\n\n[ssh_keys]\n\"srv:22\" = \"ssh-ed25519 AAAA\"\n\n[flags]\ntray_told = true\n",
    )
    .unwrap();
    let (frame, panes) = layout(0.4, r"C:\");
    save_layout(&dir, &frame, &panes).unwrap();
    let text = std::fs::read_to_string(dir.state()).unwrap();
    assert!(text.contains("\"srv:22\" = \"ssh-ed25519 AAAA\""), "{text}");
    let (state, _) = State::load(&dir);
    assert!(state.flags.tray_told);
    assert_eq!(state.frame.split, 0.4);
}

#[test]
fn state_window_geometry_uses_design_keys_and_loads_back() {
    let d = tempfile::tempdir().unwrap();
    let dir = DataDir::at(d.path());
    let (frame, panes) = layout(0.5, r"C:\");
    save_layout(&dir, &frame, &panes).unwrap();
    let window = WindowState {
        tabbed: true,
        tabs: vec![WindowGeometry {
            x: -1200,
            y: 80,
            w: 1600,
            h: 1000,
            monitor: r"\\.\DISPLAY2".into(),
            maximized: true,
        }],
    };
    save_window(&dir, &window).unwrap();
    let text = std::fs::read_to_string(dir.state()).unwrap();
    for k in [
        "[window]",
        "tabbed =",
        "[[window.tab]]",
        "monitor =",
        "maximized =",
    ] {
        assert!(text.contains(k), "{k} is missing from:\n{text}");
    }
    let (state, problem) = State::load(&dir);
    assert!(problem.is_none(), "{problem:?}");
    assert_eq!(state.window, window);
    assert_eq!(state.panes, panes, "saving the window keeps the layout");
}

#[test]
fn state_broken_file_resets_and_keeps_a_backup() {
    let d = tempfile::tempdir().unwrap();
    let dir = DataDir::at(d.path());
    std::fs::write(dir.state(), "this is [not toml").unwrap();
    let (state, problem) = State::load(&dir);
    assert_eq!(state, State::default());
    assert!(problem.is_some(), "a broken file is reported");
    let (frame, panes) = layout(0.5, r"C:\");
    save_layout(&dir, &frame, &panes).expect("state.toml is Files' own; a broken one is replaced");
    assert_eq!(State::load(&dir).0.panes, panes);
    let backup = std::fs::read_to_string(d.path().join("state.toml.bak")).unwrap();
    assert_eq!(backup, "this is [not toml");
}

/// Final review I-6: one bad value costs only its own section; the recents, the palette
/// and the layout around it load as they were, and the next save keeps them.
#[test]
fn a_bad_value_in_one_section_keeps_the_others() {
    let d = tempfile::tempdir().unwrap();
    let dir = DataDir::at(d.path());
    std::fs::write(
        dir.state(),
        "version = 1\n[flags]\ntray_told = \"yes\"\n\n[palette]\ncommands = [\"frame.swap-panes\"]\n\n\
         [[recent.folders]]\nfolder = 'C:\\src'\nvisits = 3\nlast = 2026-12-23T09:31:00Z\n\n\
         [[recent.folders]]\nfolder = 'D:\\docs'\nvisits = 1\nlast = 2026-12-24T10:00:00Z\n",
    )
    .unwrap();
    let (state, problem) = State::load(&dir);
    assert_eq!(state.recent.folders.len(), 2, "{problem:?}");
    assert_eq!(state.palette.commands, ["frame.swap-panes"]);
    assert!(!state.flags.tray_told);
    let problem = problem.expect("the bad section is reported");
    assert!(problem.to_string().contains("flags"), "{problem}");
    // A save of another section changes nothing else.
    save_palette(&dir, &state.palette).unwrap();
    let text = std::fs::read_to_string(dir.state()).unwrap();
    assert!(text.contains("folder = 'D:\\docs'"), "{text}");
}

/// Final review I-6: a file that doesn't parse is replaced on the next save, and its
/// text is kept where later saves don't overwrite it (state.toml.bak lasts one save).
#[test]
fn a_broken_file_keeps_its_text_after_later_saves() {
    let d = tempfile::tempdir().unwrap();
    let dir = DataDir::at(d.path());
    let broken = "version = 1\n[recent\nfolders = oops\n";
    std::fs::write(dir.state(), broken).unwrap();
    save_recent(&dir, &RecentState::default()).unwrap();
    let (frame, panes) = layout(0.4, r"C:\Users\u");
    save_layout(&dir, &frame, &panes).unwrap();
    save_palette(&dir, &PaletteState::default()).unwrap();
    let kept = std::fs::read_to_string(d.path().join("state.toml.broken")).unwrap();
    assert_eq!(kept, broken);
}
