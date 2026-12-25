#![forbid(unsafe_code)]
//! The Files app: wires the feature crates to Tauri commands, events and windows.

mod bindings;
mod coalesce;
mod commands;
mod logging;
mod protocols;
#[cfg(test)]
mod tests;
mod window;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use files_settings::{
    DataDir, Settings, SettingsEvent, State, WatchGuard, WindowGeometry, WindowState,
};
use tauri::Manager;
use tauri_specta::Event;

use crate::coalesce::Coalescer;
use crate::commands::layout::{LayoutDto, SAVE_EVERY};
use crate::commands::settings::{SettingsChanged, SettingsDto};

/// What every command can reach.
pub struct AppState {
    pub settings: Arc<Settings>,
    pub panes: commands::listing::Panes,
    /// The shell's COM threads, for icons (the `files-icon` protocol).
    pub shell: files_shell::StaPool,
    pub layout: Coalescer<LayoutDto>,
    pub geometry: Coalescer<WindowState>,
    /// `[recent]`: the folders visited, as state.toml keeps them.
    pub recents: Mutex<Vec<files_settings::RecentFolder>>,
    pub recents_saver: Coalescer<files_settings::RecentState>,
    /// `[palette] commands`, newest first.
    pub palette: Mutex<Vec<String>>,
    /// The main window's edges when last not maximized: what a maximized window keeps
    /// in `state.toml`, so it restores to them.
    pub normal_edges: Mutex<Option<WindowGeometry>>,
    /// `[window] tabbed` as loaded; saving the geometry keeps it.
    pub tabbed: bool,
    pub max_buttons: commands::window::MaxButtons,
    /// Windows opened after the main one, each by the folder its first tab shows,
    /// until that window asks for its layout.
    window_starts: Mutex<HashMap<String, String>>,
    windows_made: AtomicU32,
}

impl AppState {
    /// Names a new window and remembers the folder it opens on.
    pub fn new_window(&self, place: String) -> String {
        let label = format!(
            "files-{}",
            self.windows_made.fetch_add(1, Ordering::Relaxed) + 2
        );
        self.window_starts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(label.clone(), place);
        label
    }

    /// The folder a window opened by `new_window` starts on. Kept until the window
    /// closes: a page that asks twice (React's development double effects, a reload)
    /// gets the same answer.
    pub fn window_start(&self, label: &str) -> Option<String> {
        self.window_starts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(label)
            .cloned()
    }

    fn forget_window_start(&self, label: &str) {
        self.window_starts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(label);
    }
}

/// Keeps the `config.toml` watch running for as long as the app does.
struct SettingsWatch {
    _guard: Mutex<WatchGuard>,
}

pub fn run() {
    let dir = DataDir::resolve().expect("Files needs a home folder: set USERPROFILE or FILES_HOME");
    let log_guard = logging::init_logging(&dir.logs(), std::env::var("FILES_LOG").ok());
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        data = %dir.root().display(),
        "Files is starting"
    );
    let settings = Arc::new(Settings::load(dir));
    for problem in settings.problems() {
        tracing::warn!(%problem, "settings file has a problem; using defaults");
    }
    let (saved, problem) = State::load(settings.dir());
    if let Some(problem) = problem {
        tracing::warn!(%problem, "state.toml can't be read; opening the default window");
    }
    let saved_geometry = saved.window.tabs.first().cloned();
    let panes = commands::listing::Panes::default();
    let folders = settings.config().folders.clone();
    panes.set_visibility(folders.hidden, folders.system);
    let specta = bindings::specta_builder();
    let layout_dir = settings.clone();
    let layout = Coalescer::new(SAVE_EVERY, move |l: &LayoutDto| {
        if let Err(e) = files_settings::save_layout(layout_dir.dir(), &l.frame, &l.panes) {
            tracing::warn!(error = %e, "the window layout wasn't saved");
        }
    });
    let geometry_dir = settings.clone();
    let recents_dir = settings.clone();
    let recents_saver = Coalescer::new(SAVE_EVERY, move |r: &files_settings::RecentState| {
        if let Err(e) = files_settings::save_recent(recents_dir.dir(), r) {
            tracing::warn!(error = %e, "the recent folders weren't saved");
        }
    });
    let geometry = Coalescer::new(SAVE_EVERY, move |w: &WindowState| {
        if let Err(e) = files_settings::save_window(geometry_dir.dir(), w) {
            tracing::warn!(error = %e, "the window's position wasn't saved");
        }
    });
    let app = tauri::Builder::default()
        .invoke_handler(specta.invoke_handler())
        .register_asynchronous_uri_scheme_protocol("files-icon", protocols::serve_icon)
        .manage(AppState {
            settings: settings.clone(),
            panes,
            // Two, so one slow icon (a program's own, a shortcut to a server that doesn't
            // answer) doesn't hold up the icons of plain extensions; files-win lets file
            // lookups wait only for each other.
            shell: files_shell::StaPool::new(2),
            layout,
            geometry,
            recents: Mutex::new(saved.recent.folders.clone()),
            recents_saver,
            palette: Mutex::new(saved.palette.commands.clone()),
            normal_edges: Mutex::new(saved_geometry.clone().filter(|g| !g.maximized)),
            tabbed: saved.window.tabbed,
            max_buttons: commands::window::MaxButtons::default(),
            window_starts: Mutex::new(HashMap::new()),
            windows_made: AtomicU32::new(0),
        })
        .on_window_event(|window, event| match event {
            // A closed window's tabs stop reading and free their listings.
            tauri::WindowEvent::Destroyed => {
                let state = window.state::<AppState>();
                state.panes.close_window(window.label());
                state.max_buttons.forget(window.label());
                state.forget_window_start(window.label());
            }
            tauri::WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                let state = window.state::<AppState>();
                let scale =
                    commands::window::sink_scale(*scale_factor, state.settings.config().look.scale);
                state.max_buttons.rescale(window, scale);
            }
            tauri::WindowEvent::Resized(_) => {
                commands::window::announce_state(window);
                if window.label() == "main" {
                    remember_geometry(window);
                }
            }
            tauri::WindowEvent::Moved(_) if window.label() == "main" => {
                remember_geometry(window);
            }
            _ => {}
        })
        .setup(move |app| {
            specta.mount_events(app)?;
            window::build_main(app, &settings.config().look, saved_geometry.as_ref())?;
            let handle = app.handle().clone();
            let source = settings.clone();
            match settings.watch(move |event| broadcast(&handle, &source, &event)) {
                Ok(guard) => {
                    app.manage(SettingsWatch {
                        _guard: Mutex::new(guard),
                    });
                }
                Err(e) => {
                    tracing::warn!(error = %e, "can't watch config.toml; edits apply after a restart");
                }
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Files could not start its window");
    // App::run never returns: it ends the process with std::process::exit, so nothing on
    // this stack is dropped. Drop the log guard here, which waits for queued lines.
    let mut log_guard = Some(log_guard);
    app.run(move |handle, event| {
        if let tauri::RunEvent::Exit = event {
            tracing::info!("Files is exiting");
            // Changes from the last half second would otherwise be lost.
            let state = handle.state::<AppState>();
            state.layout.flush();
            state.geometry.flush();
            state.recents_saver.flush();
            drop(log_guard.take());
        }
    });
}

/// Queues the main window's edges for `state.toml`. While maximized it keeps the edges
/// the window restores to, and a minimized window is not recorded at all.
fn remember_geometry(window: &tauri::Window) {
    let Some(now) = window::geometry_of(window) else {
        return;
    };
    let state = window.state::<AppState>();
    let mut normal = state
        .normal_edges
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let geometry = if now.maximized {
        match normal.as_ref() {
            Some(edges) => WindowGeometry {
                monitor: now.monitor.clone(),
                maximized: true,
                ..edges.clone()
            },
            None => now,
        }
    } else {
        *normal = Some(now.clone());
        now
    };
    drop(normal);
    state.geometry.save(WindowState {
        tabbed: state.tabbed,
        tabs: vec![geometry],
    });
}

fn broadcast(handle: &tauri::AppHandle, settings: &Settings, event: &SettingsEvent) {
    match event {
        SettingsEvent::Changed(config) => {
            tracing::info!("config.toml changed");
            window::apply_look_everywhere(handle, &config.look);
            handle
                .state::<AppState>()
                .panes
                .set_visibility(config.folders.hidden, config.folders.system);
        }
        SettingsEvent::Problem(problem) => {
            tracing::warn!(%problem, "config.toml has a problem; keeping the last good values");
        }
        SettingsEvent::ProblemCleared => tracing::info!("config.toml problem fixed"),
    }
    let changed = SettingsChanged {
        settings: SettingsDto::of(settings),
    };
    if let Err(e) = changed.emit(handle) {
        tracing::warn!(error = %e, "couldn't send the new settings to the window");
    }
}
