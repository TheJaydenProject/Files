use files_settings::{
    CapturesState, DataDir, EditorState, EditorTab, Flags, FrameState, LinkPeerState, PaletteState,
    PaneState, RecentFolder, RecentState, SavedWindow, State, WindowGeometry, WindowTabState,
    datetime_from_unix_ms, save_captures, save_editor, save_flags, save_link_peers, save_palette,
    save_recent, save_windows, unix_ms_of,
};

/// One window tab: its frame and its two panes.
fn window_tab(split: f64, place: &str) -> WindowTabState {
    WindowTabState {
        frame: FrameState {
            source: 1,
            split,
            tree: false,
        },
        panes: vec![PaneState::at(place), PaneState::at(r"D:\")],
    }
}

/// A maximized window on a second monitor, showing its second window tab.
fn window(tabs: Vec<WindowTabState>) -> SavedWindow {
    SavedWindow {
        geometry: WindowGeometry {
            x: -1200,
            y: 80,
            w: 1600,
            h: 1000,
            monitor: r"\\.\DISPLAY2".into(),
            maximized: true,
        },
        active: 1,
        tabs,
    }
}

/// A state.toml as Files wrote it before window tabs: one geometry, one layout.
const BEFORE_WINDOW_TABS: &str = "version = 1\n\n[window]\ntabbed = true\n\n\
    [[window.tab]]\nx = 10\ny = 20\nw = 800\nh = 600\nmonitor = 'DISPLAY1'\nmaximized = false\n\n\
    [frame]\nsource = 1\nsplit = 0.3\n\n[[pane]]\nactive = 0\n[[pane.tab]]\nplace = 'C:\\src'\n\n\
    [flags]\ntray_told = true\n";

#[test]
fn state_missing_file_loads_defaults() {
    let d = tempfile::tempdir().unwrap();
    let (state, problem) = State::load(&DataDir::at(d.path()));
    assert_eq!(state, State::default());
    assert!(problem.is_none());
    assert!(
        state.windows.is_empty(),
        "no saved windows means one window with the UI's own layout"
    );
}

#[test]
fn state_saved_windows_load_back_with_design_keys() {
    let d = tempfile::tempdir().unwrap();
    let dir = DataDir::at(d.path());
    let windows = vec![
        window(vec![
            window_tab(0.3, r"C:\Users\u"),
            window_tab(0.6, r"E:\"),
        ]),
        SavedWindow {
            active: 0,
            ..window(vec![window_tab(0.5, r"F:\")])
        },
    ];
    save_windows(&dir, &windows).unwrap();
    let text = std::fs::read_to_string(dir.state()).unwrap();
    assert!(text.starts_with("version = 2\n"), "{text}");
    for k in [
        "[[window]]",
        "monitor =",
        "maximized =",
        "active =",
        "[[window.tab]]",
        "split =",
        "[[window.tab.pane]]",
        "[[window.tab.pane.tab]]",
        "place =",
    ] {
        assert!(text.contains(k), "{k} is missing from:\n{text}");
    }
    let (state, problem) = State::load(&dir);
    assert!(problem.is_none(), "{problem:?}");
    assert_eq!(state.windows, windows);
}

#[test]
fn a_state_file_from_before_window_tabs_loads_as_one_window() {
    let d = tempfile::tempdir().unwrap();
    let dir = DataDir::at(d.path());
    std::fs::write(dir.state(), BEFORE_WINDOW_TABS).unwrap();
    let (state, problem) = State::load(&dir);
    assert!(problem.is_none(), "{problem:?}");
    let [w] = state.windows.as_slice() else {
        panic!("one window: {:?}", state.windows);
    };
    assert_eq!((w.geometry.x, w.geometry.w, w.active), (10, 800, 0));
    let [tab] = w.tabs.as_slice() else {
        panic!("one window tab: {:?}", w.tabs);
    };
    assert_eq!((tab.frame.source, tab.frame.split), (1, 0.3));
    assert!(tab.frame.tree, "a file from before the tree shows it");
    assert_eq!(tab.panes[0].tabs[0].place, r"C:\src");
}

#[test]
fn saving_windows_replaces_the_old_layout_keys() {
    let d = tempfile::tempdir().unwrap();
    let dir = DataDir::at(d.path());
    std::fs::write(dir.state(), BEFORE_WINDOW_TABS).unwrap();
    let (state, _) = State::load(&dir);
    save_windows(&dir, &state.windows).unwrap();
    let text = std::fs::read_to_string(dir.state()).unwrap();
    assert!(text.starts_with("version = 2\n"), "{text}");
    for old in ["[frame]", "[[pane]]", "tabbed"] {
        assert!(!text.contains(old), "{old} is still in:\n{text}");
    }
    let (again, problem) = State::load(&dir);
    assert!(problem.is_none(), "{problem:?}");
    assert_eq!(again.windows, state.windows);
    assert!(again.flags.tray_told, "other sections stay");
}

#[test]
fn pinned_host_keys_save_under_ssh_keys_and_keep_the_rest() {
    let d = tempfile::tempdir().unwrap();
    let dir = DataDir::at(d.path());
    let palette = PaletteState {
        commands: vec!["net.connect".into()],
    };
    save_palette(&dir, &palette).unwrap();
    let mut keys = std::collections::BTreeMap::new();
    keys.insert(
        "server.example.com:22".to_owned(),
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIKey SHA256:abc".to_owned(),
    );
    files_settings::save_ssh_keys(&dir, &keys).unwrap();
    let text = std::fs::read_to_string(dir.state()).unwrap();
    // The name has a colon and dots: a quoted key in [ssh_keys], as DESIGN 8.3 shows.
    assert!(text.contains("[ssh_keys]"), "{text}");
    assert!(text.contains("\"server.example.com:22\" = "), "{text}");
    let (state, problem) = State::load(&dir);
    assert_eq!(problem, None);
    assert_eq!(state.ssh_keys, keys);
    assert_eq!(state.palette, palette, "other sections stay");
    // Forgetting the last one empties the table.
    files_settings::save_ssh_keys(&dir, &std::collections::BTreeMap::new()).unwrap();
    assert!(State::load(&dir).0.ssh_keys.is_empty());
}

#[test]
fn one_host_key_entry_is_kept_without_writing_back_the_others() {
    let d = tempfile::tempdir().unwrap();
    let dir = DataDir::at(d.path());
    let mut start = std::collections::BTreeMap::new();
    start.insert(
        "a.lan:22".to_owned(),
        "ssh-ed25519 AAAA SHA256:a".to_owned(),
    );
    files_settings::save_ssh_keys(&dir, &start).unwrap();
    // Edited by hand while Files runs: another server pinned, Files doesn't know it.
    let mut by_hand = start.clone();
    by_hand.insert(
        "b.lan:22".to_owned(),
        "ssh-ed25519 BBBB SHA256:b".to_owned(),
    );
    files_settings::save_ssh_keys(&dir, &by_hand).unwrap();
    // Files pins c.lan: the hand edit stays.
    files_settings::update_ssh_key(&dir, "c.lan:22", Some("ssh-ed25519 CCCC SHA256:c")).unwrap();
    let keys = State::load(&dir).0.ssh_keys;
    assert_eq!(keys.len(), 3, "{keys:?}");
    // Forgetting one takes only that one.
    files_settings::update_ssh_key(&dir, "a.lan:22", None).unwrap();
    let keys = State::load(&dir).0.ssh_keys;
    assert_eq!(
        keys.keys().map(String::as_str).collect::<Vec<_>>(),
        ["b.lan:22", "c.lan:22"]
    );
}

#[test]
fn link_host_keys_are_pinned_by_address_and_keep_the_rest() {
    // The key a PC opened by address held the first time, which later opens must match.
    let d = tempfile::tempdir().unwrap();
    let dir = DataDir::at(d.path());
    files_settings::update_ssh_key(&dir, "srv:22", Some("ssh-ed25519 AAAA")).unwrap();
    files_settings::update_link_host(&dir, "office-pc:47770", Some("b2ZmaWNl")).unwrap();
    files_settings::update_link_host(&dir, "10.0.0.2:47770", Some("bGFwdG9w")).unwrap();
    let text = std::fs::read_to_string(dir.state()).unwrap();
    assert!(text.contains("[link_hosts]"), "{text}");
    assert!(
        text.contains("\"office-pc:47770\" = \"b2ZmaWNl\""),
        "{text}"
    );
    let (state, problem) = State::load(&dir);
    assert_eq!(problem, None);
    assert_eq!(state.link_hosts.len(), 2);
    assert_eq!(state.ssh_keys.len(), 1, "other sections stay");
    // Forgetting one ("Forget the old key") takes only that one.
    files_settings::update_link_host(&dir, "office-pc:47770", None).unwrap();
    let hosts = State::load(&dir).0.link_hosts;
    assert_eq!(
        hosts.keys().map(String::as_str).collect::<Vec<_>>(),
        ["10.0.0.2:47770"]
    );
}

#[test]
fn flags_save_and_keep_the_rest_of_state_toml() {
    let d = tempfile::tempdir().unwrap();
    let dir = DataDir::at(d.path());
    let palette = PaletteState {
        commands: vec!["frame.swap-panes".into()],
    };
    save_palette(&dir, &palette).unwrap();
    let flags = Flags {
        tray_told: true,
        last_update_check: 1_800_000_000,
        last_crash_seen: "2026-12-28_10-00-00.000.txt".into(),
    };
    save_flags(&dir, &flags).unwrap();
    let (state, problem) = State::load(&dir);
    assert_eq!(problem, None);
    assert_eq!(
        state.flags, flags,
        "the note was shown, and when updates were asked for"
    );
    assert_eq!(state.palette, palette, "other sections stay");
}

#[test]
fn the_last_region_is_kept_as_part_two_spells_it() {
    let d = tempfile::tempdir().unwrap();
    let dir = DataDir::at(d.path());
    save_flags(
        &dir,
        &Flags {
            tray_told: true,
            ..Flags::default()
        },
    )
    .unwrap();
    let captures = CapturesState {
        last: vec![-1920, 40, 640, 480],
        last_layout: "b3f1c0de".to_owned(),
        under: vec![[-1920, 0, 1920, 1080]],
    };
    save_captures(&dir, &captures).unwrap();
    let text = std::fs::read_to_string(dir.state()).unwrap();
    assert!(
        text.contains("[captures]")
            && text.contains("last = [-1920, 40, 640, 480]")
            && text.contains("last_layout = \"b3f1c0de\""),
        "{text}"
    );
    let (state, problem) = State::load(&dir);
    assert_eq!(problem, None);
    assert_eq!(state.captures, captures);
    assert!(state.flags.tray_told, "other sections stay");
}

#[test]
fn editor_tabs_save_as_design_writes_them_and_load_back() {
    let d = tempfile::tempdir().unwrap();
    let dir = DataDir::at(d.path());
    save_flags(&dir, &Flags::default()).unwrap();
    let editor = EditorState {
        tree: false,
        tree_width: 300,
        tabs: vec![
            EditorTab {
                path: r"C:\src\notes.md".into(),
                cursor: 1204,
            },
            EditorTab {
                path: r"D:\logs\today.log".into(),
                cursor: 0,
            },
        ],
    };
    save_editor(&dir, &editor).unwrap();
    let text = std::fs::read_to_string(dir.state()).unwrap();
    assert!(
        text.contains("[[editor.tab]]"),
        "DESIGN 8.3's shape: {text}"
    );
    let (state, problem) = State::load(&dir);
    assert_eq!(problem, None);
    assert_eq!(state.editor, editor);
    assert_eq!(state.flags, Flags::default(), "other sections stay");
    // Never saved: the tree shows, 260 px wide, and no tab reopens.
    let (fresh, _) = State::load(&DataDir::at(tempfile::tempdir().unwrap().path()));
    assert_eq!((fresh.editor.tree, fresh.editor.tree_width), (true, 260));
    assert!(fresh.editor.tabs.is_empty());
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
    assert!(state.windows[0].tabs[0].frame.tree);
}

#[test]
fn state_save_windows_keeps_the_other_sections() {
    let d = tempfile::tempdir().unwrap();
    let dir = DataDir::at(d.path());
    std::fs::write(
        dir.state(),
        "version = 1\n\n[ssh_keys]\n\"srv:22\" = \"ssh-ed25519 AAAA\"\n\n[flags]\ntray_told = true\n",
    )
    .unwrap();
    let windows = vec![window(vec![window_tab(0.4, r"C:\")])];
    save_windows(&dir, &windows).unwrap();
    let text = std::fs::read_to_string(dir.state()).unwrap();
    assert!(text.contains("\"srv:22\" = \"ssh-ed25519 AAAA\""), "{text}");
    let (state, _) = State::load(&dir);
    assert!(state.flags.tray_told);
    assert_eq!(state.windows, windows);
}

#[test]
fn state_broken_file_resets_and_keeps_a_backup() {
    let d = tempfile::tempdir().unwrap();
    let dir = DataDir::at(d.path());
    std::fs::write(dir.state(), "this is [not toml").unwrap();
    let (state, problem) = State::load(&dir);
    assert_eq!(state, State::default());
    assert!(problem.is_some(), "a broken file is reported");
    let windows = vec![window(vec![window_tab(0.5, r"C:\")])];
    save_windows(&dir, &windows).expect("state.toml is Files' own; a broken one is replaced");
    assert_eq!(State::load(&dir).0.windows, windows);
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

/// A window that can't be read costs the windows only: the next start opens one window
/// with the UI's own layout, and the palette around it stays.
#[test]
fn a_bad_window_costs_only_the_windows() {
    let d = tempfile::tempdir().unwrap();
    let dir = DataDir::at(d.path());
    std::fs::write(
        dir.state(),
        "version = 2\n[palette]\ncommands = ['frame.swap-panes']\n\n[[window]]\nx = 'left'\n",
    )
    .unwrap();
    let (state, problem) = State::load(&dir);
    assert!(state.windows.is_empty(), "{:?}", state.windows);
    assert_eq!(state.palette.commands, ["frame.swap-panes"]);
    let problem = problem.expect("the bad section is reported");
    assert!(problem.to_string().contains("window"), "{problem}");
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
    save_windows(&dir, &[window(vec![window_tab(0.4, r"C:\Users\u")])]).unwrap();
    save_palette(&dir, &PaletteState::default()).unwrap();
    let kept = std::fs::read_to_string(d.path().join("state.toml.broken")).unwrap();
    assert_eq!(kept, broken);
}

/// A PC allowed to see and drive this one, as DESIGN 8.3 writes it.
fn peer(id: &str, name: &str, last_seen_ms: i64) -> LinkPeerState {
    LinkPeerState {
        id: id.into(),
        name: name.into(),
        pubkey: "c2V2ZW50ZWVuIGJ5dGVzIG9mIGtleQ==".into(),
        fingerprint: "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567".into(),
        allowed: "always".into(),
        last_seen: Some(datetime_from_unix_ms(last_seen_ms)),
    }
}

#[test]
fn peers_round_trip() {
    let d = tempfile::tempdir().unwrap();
    let dir = DataDir::at(d.path());
    save_palette(
        &dir,
        &PaletteState {
            commands: vec!["frame.swap-panes".into()],
        },
    )
    .unwrap();
    let peers = vec![
        peer("abcdefghijklmnop", "office-pc", 1_766_426_400_000),
        peer("qrstuvwxyz234567", "laptop", 1_766_430_000_000),
    ];
    save_link_peers(&dir, &peers).unwrap();
    let text = std::fs::read_to_string(dir.state()).unwrap();
    for k in [
        "[[link.peer]]",
        "id = \"abcdefghijklmnop\"",
        "name = \"office-pc\"",
        "allowed = \"always\"",
        "last_seen = 2025-12-22T18:00:00Z",
    ] {
        assert!(text.contains(k), "{k} is missing from:\n{text}");
    }
    let (state, problem) = State::load(&dir);
    assert!(problem.is_none(), "{problem:?}");
    assert_eq!(state.link.peer, peers);
    assert_eq!(
        state.palette.commands,
        ["frame.swap-panes"],
        "the rest of state.toml stays"
    );
    // Removing the last peer leaves no [[link.peer]] behind.
    save_link_peers(&dir, &[]).unwrap();
    assert!(State::load(&dir).0.link.peer.is_empty());
    let text = std::fs::read_to_string(dir.state()).unwrap();
    assert!(!text.contains("link.peer"), "{text}");
}
