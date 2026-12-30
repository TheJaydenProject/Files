//! Checks on the app's own configuration.

#[test]
fn main_window_turns_off_browser_shortcuts() {
    // Left on, F5 and Ctrl+R reload the whole UI, Ctrl+P opens print preview and Ctrl+F a
    // browser find bar; Files gives those keys its own meanings (DESIGN 8.2).
    let conf: serde_json::Value =
        serde_json::from_str(include_str!("../tauri.conf.json")).expect("tauri.conf.json");
    assert_eq!(
        conf["app"]["windows"][0]["browserAcceleratorKeys"],
        serde_json::Value::Bool(false)
    );
}

#[test]
fn main_window_is_built_with_its_theme() {
    // Rust builds it (window.rs) so the page knows its theme before the first frame.
    let conf: serde_json::Value =
        serde_json::from_str(include_str!("../tauri.conf.json")).expect("tauri.conf.json");
    assert_eq!(
        conf["app"]["windows"][0]["create"],
        serde_json::Value::Bool(false)
    );
}

#[test]
fn the_window_gets_only_the_permissions_it_uses() {
    // The UI listens for events; everything else goes through Files' own commands.
    let caps: serde_json::Value =
        serde_json::from_str(include_str!("../capabilities/main.json")).expect("main.json");
    assert_eq!(
        caps["permissions"],
        serde_json::json!(["core:event:default"])
    );
}

#[test]
fn the_editor_window_gets_the_apps_ipc() {
    // The editor is one window labelled `editor` (DESIGN FR-14): without IPC its tabs
    // could neither open nor save a file.
    let caps: serde_json::Value =
        serde_json::from_str(include_str!("../capabilities/main.json")).expect("main.json");
    let windows = caps["windows"].as_array().expect("a list of windows");
    assert!(
        windows.contains(&serde_json::json!("editor")),
        "{windows:?}"
    );
}

#[test]
fn cache_folder_matches_the_app_identifier() {
    // The cache sits next to the WebView2 profile, which Tauri names after this identifier,
    // and the uninstaller removes that one folder (DESIGN 8.1). If they drift, uninstalling
    // leaves gigabytes of cache behind.
    let conf: serde_json::Value =
        serde_json::from_str(include_str!("../tauri.conf.json")).expect("tauri.conf.json");
    assert_eq!(conf["identifier"], files_settings::APP_ID);
}
