use files_settings::{
    DataDir, FrameState, PaneState, State, WindowGeometry, WindowState, save_layout, save_window,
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
