#![forbid(unsafe_code)]
//! The Files app: wires the feature crates to Tauri commands, events and windows.

mod admin_main;
mod bindings;
pub mod cli;
mod coalesce;
mod commands;
mod crash;
mod diagnostics;
mod listening;
mod logging;
mod open_windows;
mod protocols;
mod recovery;
mod session_end;
#[cfg(test)]
mod tests;
mod updates;
mod window;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use files_settings::{DataDir, SavedWindow, Settings, SettingsEvent, State, WatchGuard};
use tauri::Manager;
use tauri_specta::Event;

use crate::coalesce::Coalescer;
use crate::commands::layout::SAVE_EVERY;
use crate::commands::settings::{SettingsChanged, SettingsDto};
use crate::open_windows::OpenWindows;

/// What every command can reach.
pub struct AppState {
    pub settings: Arc<Settings>,
    pub panes: commands::listing::Panes,
    /// The shell's COM threads, for icons (the `files-icon` protocol).
    pub shell: files_shell::StaPool,
    /// Every window's tabs and place, as state.toml keeps them.
    pub windows: OpenWindows,
    /// `[recent]`: the folders visited, as state.toml keeps them.
    pub recents: Mutex<Vec<files_settings::RecentFolder>>,
    pub recents_saver: Coalescer<files_settings::RecentState>,
    /// `[palette] commands`, newest first.
    pub palette: Mutex<Vec<String>>,
    pub max_buttons: commands::window::MaxButtons,
    /// Every file operation, one job at a time per hard disk (DESIGN D-33).
    pub jobs: files_jobs::Queue,
    /// journal.db: finished jobs and how to undo them (DESIGN 8.5, B-8).
    pub journal: Arc<files_jobs::Journal>,
    /// Where each window's panes are, for the drag over it now (DESIGN Part II).
    pub drop_zones: Mutex<HashMap<String, Vec<commands::dragdrop::DropZone>>>,
    /// Pinned Windows menu entries already reported as slow (B-9).
    pub slow_pinned: Mutex<files_shell::SlowEntries>,
    /// The elevated helper: Retry as admin, and admin mode (DESIGN §7.4).
    pub admin: Arc<files_jobs::AdminHelper>,
    /// Every job's latest progress while it runs, for any window.
    pub running_jobs: commands::ops::RunningJobs,
    /// Quit anyway was chosen: closing the last window no longer asks.
    pub quit_anyway: std::sync::atomic::AtomicBool,
    /// Where copies that never ended were going, from journal.db at the start: looked
    /// through for partial files once, when the window asks.
    pub leftovers: Mutex<Vec<std::path::PathBuf>>,
    /// This Files' hold on its instance (DESIGN §7.3): None when it couldn't tell.
    pub instance: Mutex<Option<files_ipc::PrimaryGuard>>,
    /// A different copy launched, until Switch or Keep is chosen (B-3).
    pub stale_launch: Mutex<Option<files_ipc::LaunchRequest>>,
    /// Switch was chosen: the copy to start once this one has quit.
    pub switch_to: Mutex<Option<files_ipc::LaunchRequest>>,
    /// `main`, or `main-<hash>` for a data folder chosen with FILES_HOME (DESIGN §7.3).
    pub role: String,
    /// The resident helper's watch (DESIGN §6.1): None until the windows are up.
    pub helper: Mutex<Option<files_capture::Supervisor>>,
    /// Exit Files was chosen in the tray: the helper ends with main.
    pub tray_exit: std::sync::atomic::AtomicBool,
    /// `[flags] tray_told`: the "still running in the tray" note was shown.
    pub tray_told: std::sync::atomic::AtomicBool,
    /// The tray holds Win+E now, as the helper last said (DESIGN §7.3 `hotkeys.status`).
    pub win_e_held: std::sync::atomic::AtomicBool,
    /// The capture keys the helper last said it holds (`capture.keys`).
    pub capture_keys: Mutex<Option<files_capture::KeysReport>>,
    /// Whether a recording runs, as the helper last said (`recording.state`).
    pub recording: Mutex<files_capture::RecordingState>,
    /// exit.ask was cancelled while its recording stopped: Files stays open (B-6).
    pub exit_cancelled: std::sync::atomic::AtomicBool,
    /// `files-app://` links and later launches waiting for the window in front (B-11, B-37).
    pub pending_link: commands::links::PendingLinks,
    /// `[flags] last_update_check`, in seconds since 1970 (0: never).
    pub last_update_check: std::sync::atomic::AtomicU64,
    /// A newer Files, downloaded and its signature checked, waiting to install (D-32).
    pub update_ready: Mutex<Option<updates::Ready>>,
    /// Windows a launch opened, waiting for their first paint (the Diagnostics page).
    pub opening: Mutex<HashMap<String, std::time::Instant>>,
    pub open_times: Mutex<diagnostics::OpenTimes>,
    /// The newest crash report, while Files hasn't asked about it yet (B-22).
    pub crash_unseen: Mutex<Option<String>>,
    /// `[flags] last_crash_seen`.
    pub last_crash_seen: Mutex<String>,
    /// Rows' thumbnails (the `files-thumb` protocol): set up by the first one asked for,
    /// so the cache isn't opened until a view shows pictures.
    pub thumbs: std::sync::OnceLock<files_shell::Thumbnails>,
    /// hashes.db (DESIGN 8.5), opened when a checksum is first shown or read; None
    /// inside when it couldn't be opened.
    pub hashes: std::sync::OnceLock<Option<Arc<files_index::HashStore>>>,
    /// Find duplicates' answers, until the window that asked takes them.
    pub duplicates: commands::index::FoundDuplicates,
    /// Documents opened for a window's pages (the `files-file` protocol), by token.
    pub file_tokens: protocols::FileTokens,
    /// Books whose files a book window reads (the `files-content` protocol), by token.
    pub content_tokens: protocols::ContentTokens,
    /// The image viewer windows open, and what each opened at.
    pub viewers: commands::viewer::Viewers,
    /// Pictures marked in a viewer (Space), per folder, for the session.
    pub marks: commands::viewer::Marks,
    /// Folder-size walks running, and what their caps left out.
    pub size_walks: commands::sizes::SizeWalks,
    /// Each tab's disk-usage view.
    pub usages: commands::sizes::Usages,
    /// Remote places: live connections, trusted host keys, questions waiting.
    pub net: commands::net::Net,
    /// Files waiting for the editor window, and big files' line indexes.
    pub editors: commands::editor::Editors,
    /// The editor's byte view: each file's edits over its bytes.
    pub byte_files: commands::editor_bytes::ByteFiles,
    /// The terminals' shells (Ctrl+J).
    pub terminals: commands::terminal::Terminals,
    /// Where each PDF and book was left (reading.toml); the Books shelf reads it too.
    pub reading: Arc<commands::readers::Reading>,
    /// What reading.toml left out as it loaded, said once by the first window that asks.
    pub reading_problem: Mutex<Option<String>>,
    /// The PDF readers asked to close, saving their ink first.
    pub reader_closes: commands::readers::ReaderCloses,
    /// The PDF readers holding ink not saved yet, which quitting asks about.
    pub reader_ink: commands::readers::ReaderInk,
    /// Link: server mode, its consent questions, who views this PC (DESIGN FR-17).
    pub link: commands::link::LinkService,
    /// Copies of the editor's unsaved text kept as Windows ends the session (DESIGN 10).
    pub recovery: recovery::Recovery,
    /// What every window tells about the session ending, made with the first window.
    pub session_watch: std::sync::OnceLock<Arc<session_end::SessionWatch>>,
    /// Which windows' pages hear the exit questions yet, and the questions waiting for one.
    pub listening: listening::Listening,
}

impl AppState {
    /// The checksums kept, from `hashes.db` in the data folder (not the cache: they are
    /// kept to check files against later); None when it can't be opened.
    pub fn hash_store(&self) -> Option<Arc<files_index::HashStore>> {
        self.hashes
            .get_or_init(|| {
                let file = self.settings.dir().root().join("hashes.db");
                match files_index::HashStore::open(&file) {
                    Ok(store) => {
                        let store = Arc::new(store);
                        self.panes.use_hashes(Arc::clone(&store));
                        Some(store)
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "checksums can't be kept");
                        None
                    }
                }
            })
            .clone()
    }

    /// Thumbnails, from `cache\thumbs.db` up to `[thumbs] max_cache_gib`, else the shell.
    pub fn thumbnails(&self) -> &files_shell::Thumbnails {
        self.thumbs.get_or_init(|| {
            let gib = u64::from(self.settings.config().thumbs.max_cache_gib);
            let file = self.settings.dir().cache().join("thumbs.db");
            let cache = match files_shell::ThumbCache::open(&file, gib << 30) {
                Ok(cache) => Some(cache),
                Err(e) => {
                    tracing::warn!(error = %e, "thumbnails go uncached");
                    None
                }
            };
            // Four COM threads, as DESIGN 12's thumbnail budget assumes.
            files_shell::Thumbnails::new(
                Arc::new(files_shell::ShellThumbs),
                cache,
                4,
                files_shell::THUMB_TIMEOUT,
            )
        })
    }

    /// What every way out of Files does first: an exit, and an update's installer, which
    /// ends Files at once.
    pub fn save_before_exit(&self) {
        // Changes from the last half second would otherwise be lost.
        self.windows.flush();
        self.recents_saver.flush();
        self.reading.flush();
        // Closing the pipe ends the elevated helper, if it runs.
        self.admin.turn_off();
    }

    /// Saves `[flags]` as they stand now: each flag goes in whole, so none is lost.
    pub fn save_flags(&self) {
        use std::sync::atomic::Ordering::SeqCst;
        let flags = files_settings::Flags {
            tray_told: self.tray_told.load(SeqCst),
            last_update_check: self.last_update_check.load(SeqCst),
            last_crash_seen: self
                .last_crash_seen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
        };
        if let Err(e) = files_settings::save_flags(self.settings.dir(), &flags) {
            tracing::warn!(error = %e, "state.toml didn't keep its [flags]");
        }
    }
}

/// The app's config and assets, built into files.exe once for every use.
fn context() -> tauri::Context<tauri::Wry> {
    tauri::generate_context!()
}

/// `files.exe --capture`: the resident helper for this data folder (DESIGN §6.1).
pub fn run_capture_helper() -> i32 {
    let Ok(dir) = DataDir::resolve() else {
        return 1;
    };
    let main_role =
        commands::instance::instance_role(std::env::var("FILES_HOME").ok().as_deref(), dir.root());
    let role = commands::tray::helper_role(&main_role);
    // The helper writes no log, so its crash reports carry none.
    files_win::write_minidumps_to(dir.crashes());
    crash::install_panic_hook(dir.crashes(), Vec::new);
    let (Ok(pipe), Ok(files_exe)) = (commands::tray::helper_pipe(&role), std::env::current_exe())
    else {
        return 1;
    };
    // Only the everyday Files' helper holds Win+E, and only while takeover says the tray
    // holds it: at sign-in it starts before any main does.
    let hold_win_e = role == "capture"
        && files_shell::Takeover::new(files_shell::RegRoot::user())
            .status()
            .tray_holds_win_e;
    // At sign-in no main runs to push the settings: the helper reads them itself.
    let settings = commands::capture::capture_settings(&Settings::load(dir).config());
    files_capture::run_helper(files_capture::HelperOptions {
        // Only the everyday Files takes the capture keys: a copy with a data folder of
        // its own (a test, a portable copy) leaves them to it, as with Win+E.
        takes_keys: role == "capture",
        role,
        pipe,
        files_exe,
        hold_win_e,
        settings,
    })
}

/// Keeps the `config.toml` watch running for as long as the app does.
struct SettingsWatch {
    _guard: Mutex<WatchGuard>,
}

pub use admin_main::run_admin_helper;

pub fn run(cli: cli::Cli) {
    let dir = DataDir::resolve().expect("Files needs a home folder: set USERPROFILE or FILES_HOME");
    // One Files per data folder (DESIGN §7.3): a later launch hands its work over and ends.
    let role =
        commands::instance::instance_role(std::env::var("FILES_HOME").ok().as_deref(), dir.root());
    let instance = match files_ipc::acquire(&role) {
        Ok(files_ipc::Instance::Primary(guard)) => Some(guard),
        Ok(files_ipc::Instance::Secondary(link)) => {
            std::process::exit(commands::instance::hand_over(&link))
        }
        // Without the check, this Files runs as if it were the only one.
        Err(e) => {
            eprintln!("Files couldn't check for another running copy: {e}");
            None
        }
    };
    // Nothing is running to quit.
    if cli.exit {
        cli::CliIo::out(&mut cli::ConsoleIo::default(), "Files isn't running.");
        commands::instance::warn_on_exit();
        return;
    }
    // Nothing is running to wait for, so --update checks and installs now (DESIGN §7.1).
    if cli.update {
        let updater_only = tauri::Builder::default()
            .plugin(tauri_plugin_updater::Builder::new().build())
            .build(context());
        let code = match updater_only {
            Ok(app) => updates::update_from_cli(app.handle(), &mut cli::ConsoleIo::default()),
            Err(e) => {
                cli::CliIo::err(&mut cli::ConsoleIo::default(), &e.to_string());
                cli::ExitCode::Error
            }
        };
        std::process::exit(code as i32);
    }
    let first_launch = cli::launch_action(&cli);
    let log_guard = logging::init_logging(&dir.logs(), std::env::var("FILES_LOG").ok());
    // DESIGN 13: a panic writes a report with the log's last lines; a crash the panic
    // hook never sees leaves a minidump.
    let crashes = dir.crashes();
    files_win::write_minidumps_to(crashes.clone());
    let logs = dir.logs();
    crash::install_panic_hook(crashes.clone(), move || {
        logging::tail(&logs, crash::LOG_LINES)
    });
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        data = %dir.root().display(),
        "Files is starting"
    );
    let journal_path = dir.root().join("journal.db");
    // Off the start's path: only the first toast needs it.
    let cache = dir.cache();
    std::thread::spawn(move || commands::ops::register_for_toasts(&cache));
    // Links this Files switched on before files.text: existed get it (final review A-M10).
    std::thread::spawn(commands::links::repair_links);
    let settings = Arc::new(Settings::load(dir));
    for problem in settings.problems() {
        tracing::warn!(%problem, "settings file has a problem; using defaults");
    }
    let (saved, problem) = State::load(settings.dir());
    if let Some(problem) = problem {
        tracing::warn!(%problem, "state.toml can't be read; opening the default window");
    }
    // A crash report newer than the last one asked about: "Files closed unexpectedly".
    let crash_unseen = crash::newest(&crashes)
        .and_then(|report| report.file_name()?.to_str().map(str::to_owned))
        .filter(|newest| *newest > saved.flags.last_crash_seen);
    let journal = Arc::new(files_jobs::Journal::open(&journal_path).unwrap_or_else(|e| {
        tracing::warn!(problem = %e.detail.as_deref().unwrap_or(&e.message), "journal.db can't be opened; undo lasts this run only");
        files_jobs::Journal::in_memory().expect("an in-memory journal opens")
    }));
    let undo = &settings.config().undo;
    if let Err(e) = journal.prune(undo.keep_days, undo.max_ops, files_jobs::now_ms()) {
        tracing::warn!(problem = %e.message, "the undo journal couldn't be trimmed");
    }
    // Copies that never ended (Files was killed): their targets, looked through once.
    let leftovers = journal.copies_left().unwrap_or_default();
    if let Err(e) = journal.forget_copies_left() {
        tracing::warn!(problem = %e.message, "the unfinished copies couldn't be forgotten");
    }
    let panes = commands::listing::Panes::default();
    let folders = settings.config().folders.clone();
    panes.set_visibility(folders.hidden, folders.system);
    panes.set_captures_folder(commands::capture::capture_settings(&settings.config()).folder);
    let git = &settings.config().git;
    panes.set_git(git.show, git.clean);
    // Remote places: nothing connects until asked (DESIGN FR-10).
    let net = commands::net::Net::new(settings.clone(), saved.ssh_keys.clone());
    panes.use_remotes(net.source());
    let specta = bindings::specta_builder();
    let windows_dir = settings.clone();
    // Started for a folder (a double-click, Win+E): just that window, as Explorer opens
    // one, not every window from last time as well.
    let explorer_config = settings.config().explorer.clone();
    let just_its_window = cli::opens_just_its_window(
        &first_launch,
        explorer_config.win_e_opens == files_settings::WinEOpens::Files,
    );
    // Where Files' main window was last time, for that one window.
    let last_place = saved.windows.first().map(|w| w.geometry.clone());
    let first_windows = if just_its_window {
        Vec::new()
    } else {
        saved.windows
    };
    let windows = OpenWindows::new(first_windows, SAVE_EVERY, move |w: &Vec<SavedWindow>| {
        if let Err(e) = files_settings::save_windows(windows_dir.dir(), w) {
            tracing::warn!(error = %e, "the windows and their tabs weren't saved");
        }
    });
    if just_its_window {
        let folder = match &first_launch {
            cli::LaunchAction::NewWindow(folder) => {
                let cwd = std::env::current_dir().unwrap_or_default();
                folder.as_deref().map(|f| cli::resolve_folder(f, &cwd))
            }
            _ => commands::instance::win_e_folder(&explorer_config),
        };
        windows.set_layout("main", commands::instance::layout_at(folder.as_deref()));
        // Where Files was last time, not wherever Windows puts a new window.
        if let Some(place) = last_place {
            windows.moved("main", place);
        }
    }
    let starts = windows.starts();
    let recents_dir = settings.clone();
    let recents_saver = Coalescer::new(SAVE_EVERY, move |r: &files_settings::RecentState| {
        if let Err(e) = files_settings::save_recent(recents_dir.dir(), r) {
            tracing::warn!(error = %e, "the recent folders weren't saved");
        }
    });
    let (reading_store, reading_problem) = files_settings::ReadingStore::load(settings.dir());
    if let Some(problem) = &reading_problem {
        tracing::warn!(problem = %problem, "some reading positions were left out");
    }
    let reading_problem = reading_problem.map(|p| format!("reading.toml: {}", p.message));
    let reading_dir = settings.clone();
    let reading = Arc::new(commands::readers::Reading::new(
        reading_store,
        commands::readers::READING_SAVE_EVERY,
        move |r: &files_settings::ReadingStore| {
            if let Err(e) = files_settings::save_reading(reading_dir.dir(), r) {
                tracing::warn!(error = %e, "the reading positions weren't saved");
            }
        },
    ));
    panes.use_reading(Arc::clone(&reading));
    panes.set_books_folder(commands::readers::books_folder(
        settings.dir(),
        &settings.config().books,
    ));
    let admin = commands::admin::new_helper(settings.config().admin.minutes);
    let jobs = commands::ops::new_queue();
    jobs.set_elevator(admin.clone());
    let app = tauri::Builder::default()
        .invoke_handler(specta.invoke_handler())
        // Its JavaScript commands stay unreachable: no capability grants them.
        .plugin(tauri_plugin_updater::Builder::new().build())
        .register_asynchronous_uri_scheme_protocol("files-icon", protocols::serve_icon)
        .register_asynchronous_uri_scheme_protocol("files-thumb", protocols::serve_thumb)
        .register_asynchronous_uri_scheme_protocol("files-file", protocols::serve_file)
        .register_asynchronous_uri_scheme_protocol("files-content", protocols::serve_content)
        .manage(AppState {
            settings: settings.clone(),
            panes,
            // Two, so one slow icon (a program's own, a shortcut to a server that doesn't
            // answer) doesn't hold up the icons of plain extensions; files-win lets file
            // lookups wait only for each other.
            shell: files_shell::StaPool::new(2),
            windows,
            recents: Mutex::new(saved.recent.folders.clone()),
            recents_saver,
            palette: Mutex::new(saved.palette.commands.clone()),
            max_buttons: commands::window::MaxButtons::default(),
            jobs,
            journal,
            drop_zones: Mutex::default(),
            slow_pinned: Mutex::default(),
            admin,
            running_jobs: commands::ops::RunningJobs::default(),
            quit_anyway: std::sync::atomic::AtomicBool::new(false),
            leftovers: Mutex::new(leftovers),
            instance: Mutex::new(instance),
            stale_launch: Mutex::default(),
            switch_to: Mutex::default(),
            role: role.clone(),
            helper: Mutex::default(),
            tray_exit: std::sync::atomic::AtomicBool::new(false),
            tray_told: std::sync::atomic::AtomicBool::new(saved.flags.tray_told),
            win_e_held: std::sync::atomic::AtomicBool::new(false),
            capture_keys: Mutex::default(),
            recording: Mutex::default(),
            exit_cancelled: std::sync::atomic::AtomicBool::new(false),
            pending_link: commands::links::PendingLinks::default(),
            last_update_check: std::sync::atomic::AtomicU64::new(saved.flags.last_update_check),
            update_ready: Mutex::new(None),
            opening: Mutex::new(HashMap::new()),
            open_times: Mutex::new(diagnostics::OpenTimes::default()),
            crash_unseen: Mutex::new(crash_unseen),
            last_crash_seen: Mutex::new(saved.flags.last_crash_seen.clone()),
            thumbs: std::sync::OnceLock::new(),
            hashes: std::sync::OnceLock::new(),
            duplicates: commands::index::FoundDuplicates::default(),
            file_tokens: protocols::FileTokens::default(),
            content_tokens: protocols::ContentTokens::default(),
            viewers: commands::viewer::Viewers::default(),
            marks: commands::viewer::Marks::default(),
            size_walks: commands::sizes::SizeWalks::default(),
            usages: commands::sizes::Usages::default(),
            net,
            editors: commands::editor::Editors::default(),
            byte_files: commands::editor_bytes::ByteFiles::default(),
            terminals: commands::terminal::Terminals::default(),
            reading,
            reading_problem: Mutex::new(reading_problem),
            reader_closes: commands::readers::ReaderCloses::default(),
            reader_ink: commands::readers::ReaderInk::default(),
            link: commands::link::LinkService::default(),
            recovery: recovery::Recovery::new(settings.dir().root()),
            session_watch: std::sync::OnceLock::new(),
            listening: listening::Listening::default(),
        })
        .on_page_load(|webview, payload| {
            if payload.event() == tauri::webview::PageLoadEvent::Started {
                // A page loading (again) hears no exit question until it says it listens.
                let state = webview.state::<AppState>();
                state.listening.page_started(webview.label());
                // Every window hears Windows ending the session, so none ends it with work
                // lost.
                session_end::watch(&webview.window());
            }
        })
        .on_window_event(|window, event| match event {
            // Closed by the user; Exit closes windows without asking, and keeps them all.
            tauri::WindowEvent::CloseRequested { api, .. } => {
                // The editor with unsaved changes asks first; its answer closes it again.
                if window.label() == commands::editor::EDITOR
                    && commands::editor::ask_before_closing(window.app_handle())
                {
                    api.prevent_close();
                    return;
                }
                // A PDF reader saves its ink first: its page closes it once saved.
                if commands::readers::hold_close(window) {
                    api.prevent_close();
                    return;
                }
                let state = window.state::<AppState>();
                let is_last = window.app_handle().webview_windows().len() <= 1;
                // A viewer, a reader or the editor just closes: it never hides to the tray,
                // nor keeps a layout (the editor keeps its tabs itself).
                let is_viewer = commands::readers::is_document_window(window.label())
                    || window.label() == commands::editor::EDITOR;
                // close_to_tray: the last window hides, and Files runs on in the tray.
                if !is_viewer && commands::tray::hides_to_tray(&state, is_last) {
                    api.prevent_close();
                    commands::tray::hide_to_tray(window, &state);
                    return;
                }
                // Not the last window: a program running in its terminal would end with it,
                // so it asks first; Close anyway ends them and closes it again (review H10).
                let programs_here = state.terminals.programs_running_in(window.label());
                if commands::terminal::closing_window_asks(is_last, programs_here) {
                    api.prevent_close();
                    commands::terminal::ask_before_closing(window, programs_here);
                    return;
                }
                // The last window closing quits Files, and not from the tray's Exit.
                if is_last {
                    commands::tray::begin_quit(&state.tray_exit, false);
                }
                // The last window closing ends Files, and the helper with it unless it stays
                // resident: a recording would be cut short, so this window asks first (B-C1),
                // as Exit does. Each question goes to this window's page, now or once it
                // listens; closed again before it ever listened, the window closes.
                let mut insists = false;
                if commands::app::closing_asks(
                    is_last,
                    commands::tray::helper_exits_with_main(&state),
                    commands::app::recording_runs(&state),
                ) {
                    let paused = state
                        .recording
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .paused;
                    let question = commands::app::ExitDuringRecording { paused };
                    if listening::hold_to_ask(window, listening::Waiting::Recording(question)) {
                        api.prevent_close();
                        return;
                    }
                    insists = true;
                }
                // The last window closing quits Files: with jobs running, an editor's
                // unsaved changes or a program in a terminal, it asks next.
                let busy = commands::app::busy(&state);
                let confirmed = state.quit_anyway.load(std::sync::atomic::Ordering::SeqCst);
                let question = listening::Waiting::Quit(commands::app::quit_question(busy));
                if !insists
                    && commands::app::asks_before_quitting(is_last, busy, confirmed)
                    && listening::hold_to_ask(window, question)
                {
                    api.prevent_close();
                } else if !is_viewer {
                    state.windows.close(window.label());
                }
            }
            // A closed window's tabs stop reading and free their listings.
            tauri::WindowEvent::Destroyed => {
                let state = window.state::<AppState>();
                state.listening.forget(window.label());
                state.size_walks.stop_quiet_window(window.label());
                state.panes.close_window(window.label());
                // Its terminals' shells end with it: none runs on, hidden.
                state.terminals.close_window(window.label());
                state.file_tokens.forget_window(window.label());
                state.content_tokens.forget_window(window.label());
                state.reader_closes.forget(window.label());
                state.reader_ink.forget(window.label());
                commands::viewer::forget(window.app_handle(), window.label());
                // A Link window's session ends with it.
                commands::link::forget_window(window.app_handle(), window.label());
                if window.label() == commands::editor::EDITOR {
                    commands::editor::forget(window.app_handle());
                    state.byte_files.clear();
                }
                state.max_buttons.forget(window.label());
                let mut zones = state.drop_zones.lock().unwrap_or_else(PoisonError::into_inner);
                zones.remove(window.label());
                drop(zones);
                commands::dragdrop::forget(window.label());
                state.net.window_closed(window.label());
            }
            tauri::WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                let state = window.state::<AppState>();
                let scale =
                    commands::window::sink_scale(*scale_factor, state.settings.config().look.scale);
                state.max_buttons.rescale(window, scale);
            }
            tauri::WindowEvent::Resized(_) => {
                commands::window::announce_state(window);
                remember_geometry(window);
            }
            tauri::WindowEvent::Moved(_) => remember_geometry(window),
            _ => {}
        })
        .setup(move |app| {
            specta.mount_events(app)?;
            // Git state reads in the background and reaches the panes and windows.
            let repos = commands::git::start_repos(app.handle());
            app.state::<AppState>().panes.use_repos(repos);
            // The offline cache keeps to [cache] while Files runs.
            commands::net::start_cleanups(app.handle().clone());
            commands::net::start_edit_watch(app.handle().clone());
            commands::net::tell_question_ends(app.handle());
            // Sorting by Type follows the names the Type column shows (the shell's).
            files_vfs::use_type_names(files_shell::type_name_of);
            // The Books shelf sorts by what its Title, Author and Progress columns show.
            let shelf = app.state::<AppState>().panes.shelf();
            files_vfs::use_book_keys(move |path, size, modified_ms| {
                shelf.sort_keys(path, size, modified_ms)
            });
            commands::admin::tell_windows(app.handle());
            let look = settings.config().look.clone();
            // A first launch for a PDF or book opens only its reader: last time's windows
            // stay as they were, for the next launch that asks for Files.
            let starts = if cli::opens_only_its_reader(&first_launch) {
                Vec::new()
            } else {
                starts
            };
            // The main window opens last, so it ends up in front with the keys.
            for (label, place) in starts.iter().rev() {
                let built = window::build_window(app.handle(), label, &look, place.as_ref());
                if label == "main" {
                    built?;
                } else if let Err(e) = built {
                    tracing::warn!(error = %e, window = label, "a window from last time didn't open");
                    app.state::<AppState>().windows.forget(label);
                }
            }
            // Started at a folder, with --new-window or by Win+E: that window opens in front.
            match &first_launch {
                // Its window is the main one, opened above.
                _ if just_its_window => {}
                cli::LaunchAction::NewWindow(folder) => {
                    commands::instance::open_window_at(app.handle(), folder.as_deref());
                }
                cli::LaunchAction::WinE => commands::instance::open_win_e_window(app.handle()),
                cli::LaunchAction::OpenLink(uri) => commands::links::open_link(app.handle(), uri),
                cli::LaunchAction::OpenLinkPrompt(id) => commands::links::hand_to_front(
                    app.handle(),
                    commands::links::LinkAnswer::ConnectLink { id: id.clone() },
                ),
                cli::LaunchAction::Tray(action) => {
                    commands::tray::tray_launch(app.handle(), *action);
                }
                // SIMPLIFICATION: a first launch for a picture opens last time's windows
                // too, with the viewer over them; a later launch opens just the viewer.
                cli::LaunchAction::OpenViewer(file) => {
                    let cwd = std::env::current_dir().unwrap_or_default();
                    let file = cli::resolve_folder(file, &cwd);
                    commands::viewer::open_viewer(
                        app.handle(),
                        std::path::Path::new(&file),
                        Some("main"),
                    );
                }
                cli::LaunchAction::OpenText(file) => {
                    let cwd = std::env::current_dir().unwrap_or_default();
                    let file = cli::resolve_folder(file, &cwd);
                    commands::editor::open_in_editor(app.handle(), vec![file]);
                }
                // Its reader alone, where Windows puts a new window.
                cli::LaunchAction::OpenPdf(file) => {
                    let cwd = std::env::current_dir().unwrap_or_default();
                    let file = cli::resolve_folder(file, &cwd);
                    commands::readers::open_reader(
                        app.handle(),
                        commands::readers::ReaderKind::Pdf,
                        std::path::Path::new(&file),
                        None,
                    );
                }
                cli::LaunchAction::OpenBook(file) => {
                    let cwd = std::env::current_dir().unwrap_or_default();
                    let file = cli::resolve_folder(file, &cwd);
                    commands::readers::open_reader(
                        app.handle(),
                        commands::readers::ReaderKind::Book,
                        std::path::Path::new(&file),
                        None,
                    );
                }
                // --update with no Files running ended before the app was built.
                cli::LaunchAction::Front | cli::LaunchAction::Quit | cli::LaunchAction::Update => {}
                // B-37: the main window, still loading, takes these as it starts.
                cli::LaunchAction::RunCommand { id, args } => commands::links::hand_to_front(
                    app.handle(),
                    cli::run_answer(id, args.as_deref()),
                ),
                cli::LaunchAction::OpenTab(path) | cli::LaunchAction::Select(path) => {
                    let cwd = std::env::current_dir().unwrap_or_default();
                    let path = cli::resolve_folder(path, &cwd);
                    let answer = if matches!(first_launch, cli::LaunchAction::Select(_)) {
                        cli::select_answer(std::path::Path::new(&path))
                    } else {
                        cli::open_tab_answer(std::path::Path::new(&path))
                    };
                    commands::links::hand_to_front(app.handle(), answer);
                }
            }
            // Later launches reach this one once its windows exist.
            let (asked, launches) = (app.handle().clone(), app.handle().clone());
            let state = app.state::<AppState>();
            let instance = state.instance.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(guard) = instance.as_ref()
                && let Err(e) = guard.serve(
                    move |request| {
                        let pending = &asked.state::<AppState>().pending_link;
                        commands::instance::admits(pending, request)
                    },
                    move |request| commands::instance::take_launch(&launches, request),
                )
            {
                tracing::warn!(error = %e, "later launches can't reach this Files: its pipe's name is taken");
            }
            drop(instance);
            // The resident helper: the tray icon, kept running while Files runs (§6.1).
            let helper_role = commands::tray::helper_role(&state.role);
            if let (Ok(pipe), Ok(files_exe)) =
                (commands::tray::helper_pipe(&helper_role), std::env::current_exe())
            {
                let (tray, held, keys, captured, recording, restarted, gone) = (
                    app.handle().clone(),
                    app.handle().clone(),
                    app.handle().clone(),
                    app.handle().clone(),
                    app.handle().clone(),
                    app.handle().clone(),
                    app.handle().clone(),
                );
                let supervisor = files_capture::supervise(
                    files_capture::HelperLaunch { files_exe, pipe },
                    files_capture::SupervisorCalls {
                        on_tray: Arc::new(move |item| commands::tray::tray_action(&tray, item)),
                        on_held: Arc::new(move |is_held| {
                            held.state::<AppState>()
                                .win_e_held
                                .store(is_held, std::sync::atomic::Ordering::SeqCst);
                        }),
                        on_keys: Arc::new(move |report| {
                            *keys
                                .state::<AppState>()
                                .capture_keys
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner) = Some(report);
                        }),
                        on_capture: Arc::new(move |event| {
                            commands::capture::capture_ended(&captured, &event);
                        }),
                        on_recording: Arc::new(move |now| {
                            *recording
                                .state::<AppState>()
                                .recording
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner) = now;
                        }),
                        on_restart: Arc::new(move || {
                            commands::tray::helper_restarted(&restarted);
                        }),
                        // A helper that went (a crash, Task Manager) records nothing and
                        // holds no keys: main mustn't go on believing it does (B-I1).
                        on_gone: Arc::new(move || {
                            let state = gone.state::<AppState>();
                            *state.recording.lock().unwrap_or_else(PoisonError::into_inner) =
                                files_capture::RecordingState::default();
                            *state
                                .capture_keys
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner) = None;
                        }),
                    },
                );
                // Never "let go" at start: the helper may hold Win+E for an Explorer that
                // ignores it until it restarts.
                if settings.config().explorer.tray_holds_win_e {
                    supervisor.hold_win_e(true);
                }
                *state.helper.lock().unwrap_or_else(PoisonError::into_inner) = Some(supervisor);
            }
            // Link's server mode follows link.serve for as long as Files runs.
            commands::link::start(app.handle());
            // The snip key, the sign-in start, the helper's settings and server mode, as
            // config.toml says now: an edit made while Files was closed takes effect (B-10).
            commands::settings::apply(&state, commands::settings::on_start());
            updates::watch_for_updates(app.handle(), &state.role);
            // Folder opening needs the stub while takeover is on; its folder counts as
            // rebuildable. Only the everyday Files' release build rewrites it.
            if !cfg!(debug_assertions) && state.role == "main" {
                commands::explorer::ensure_stub_now();
            }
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
        .build(context())
        .expect("Files could not start its window");
    // App::run never returns: it ends the process with std::process::exit, so nothing on
    // this stack is dropped. Drop the log guard here, which waits for queued lines.
    let mut log_guard = Some(log_guard);
    app.run(move |handle, event| {
        if let tauri::RunEvent::Exit = event {
            tracing::info!("Files is exiting");
            let state = handle.state::<AppState>();
            state.save_before_exit();
            let helper = state
                .helper
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            if let Some(helper) = helper {
                helper.stop(commands::tray::helper_exits_with_main(&state));
            }
            commands::instance::finish_switch(&state);
            drop(log_guard.take());
        }
    });
}

/// Queues a window's edges for `state.toml`; a minimized window is not recorded at all.
fn remember_geometry(window: &tauri::Window) {
    if let Some(now) = window::geometry_of(window) {
        window
            .state::<AppState>()
            .windows
            .moved(window.label(), now);
    }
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
            handle
                .state::<AppState>()
                .panes
                .set_git(config.git.show, config.git.clean);
            handle
                .state::<AppState>()
                .panes
                .set_books_folder(commands::readers::books_folder(
                    settings.dir(),
                    &config.books,
                ));
            handle
                .state::<AppState>()
                .admin
                .set_minutes(config.admin.minutes);
            commands::tray::apply_at_login(&handle.state::<AppState>().role, config);
            commands::capture::sync_snip(&handle.state::<AppState>());
            commands::capture::push_settings(&handle.state::<AppState>());
            commands::link::apply_settings(&handle.state::<AppState>());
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
