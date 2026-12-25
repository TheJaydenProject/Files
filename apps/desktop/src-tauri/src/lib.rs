#![forbid(unsafe_code)]
//! The Files app: wires the feature crates to Tauri commands, events and windows.

mod bindings;
mod commands;
mod logging;
#[cfg(test)]
mod tests;
mod window;

use std::sync::{Arc, Mutex};

use files_settings::{DataDir, Settings, SettingsEvent, WatchGuard};
use tauri::Manager;
use tauri_specta::Event;

use crate::commands::layout::{LayoutSaver, SAVE_EVERY};
use crate::commands::settings::{SettingsChanged, SettingsDto};

/// What every command can reach.
pub struct AppState {
    pub settings: Arc<Settings>,
    pub panes: commands::listing::Panes,
    pub layout: LayoutSaver,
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
    let specta = bindings::specta_builder();
    let layout_dir = settings.clone();
    let layout = LayoutSaver::new(SAVE_EVERY, move |l| {
        if let Err(e) = files_settings::save_layout(layout_dir.dir(), &l.frame, &l.panes) {
            tracing::warn!(error = %e, "the window layout wasn't saved");
        }
    });
    let app = tauri::Builder::default()
        .invoke_handler(specta.invoke_handler())
        .manage(AppState {
            settings: settings.clone(),
            panes: commands::listing::Panes::default(),
            layout,
        })
        .on_window_event(|window, event| {
            // A closed window's tabs stop reading and free their listings.
            if let tauri::WindowEvent::Destroyed = event {
                window
                    .state::<AppState>()
                    .panes
                    .close_window(window.label());
            }
        })
        .setup(move |app| {
            specta.mount_events(app)?;
            window::build_main(app, settings.config().look.theme)?;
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
            // A layout change from the last half second would otherwise be lost.
            handle.state::<AppState>().layout.flush();
            drop(log_guard.take());
        }
    });
}

fn broadcast(handle: &tauri::AppHandle, settings: &Settings, event: &SettingsEvent) {
    match event {
        SettingsEvent::Changed(_) => tracing::info!("config.toml changed"),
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
