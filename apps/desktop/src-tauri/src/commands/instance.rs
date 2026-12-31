//! One Files per data folder (DESIGN §7.3, B-3): a later launch hands its work to the
//! running instance and exits; a different copy of Files is asked about first.

use std::path::Path;
use std::sync::PoisonError;
use std::sync::atomic::Ordering;
use std::time::Duration;

use files_core::{ErrorCode, IpcError};
use files_ipc::{ForwardError, LaunchRequest, SecondaryLink};
use files_settings::{FrameState, PaneState};
use tauri::Manager;
use tauri_specta::Event;

use crate::AppState;
use crate::cli::{Cli, LaunchAction, launch_action, resolve_folder};
use crate::commands::layout::{LayoutDto, WindowLayoutDto};

/// How long a later launch waits for the running instance (DESIGN §7.1: exit code 3).
const ANSWER_WITHIN: Duration = Duration::from_secs(5);

/// Sent to the windows when a different copy of Files was launched (B-3).
#[derive(Debug, Clone, serde::Serialize, specta::Type, tauri_specta::Event)]
pub struct StaleCopy {
    pub message: String,
}

/// Which instance this Files is: `main` for the usual data folder. A folder chosen with
/// FILES_HOME is a Files of its own, named by the folder's hash, so a scratch or portable
/// copy never hands its launches to the one you use every day.
pub fn instance_role(files_home: Option<&str>, root: &Path) -> String {
    if files_home.is_none_or(|home| home.trim().is_empty()) {
        return "main".to_owned();
    }
    let folder = root.to_string_lossy().to_lowercase();
    let hash: String = files_win::sha256(folder.as_bytes())[..4]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("main-{hash}")
}

fn own_exe() -> String {
    std::env::current_exe()
        .map(|exe| exe.display().to_string())
        .unwrap_or_default()
}

/// This process's launch, as the running instance takes it.
fn this_launch() -> LaunchRequest {
    LaunchRequest {
        args: std::env::args_os()
            .skip(1)
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect(),
        cwd: std::env::current_dir()
            .map(|dir| dir.display().to_string())
            .unwrap_or_default(),
        exe_path: own_exe(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
    }
}

/// A later launch hands its work over; the process's exit code (DESIGN §7.1).
pub fn hand_over(link: &SecondaryLink) -> i32 {
    let launch = this_launch();
    if launch.args.iter().any(|arg| arg == "--exit") {
        warn_on_exit();
    }
    let handed = link.forward(&launch, ANSWER_WITHIN);
    if let Err(e) = &handed {
        eprintln!("{e}");
    }
    exit_code_of(&handed)
}

/// A later launch's exit code for what handing over came to (DESIGN §7.1): 3 when the
/// running Files didn't answer, 1 when it couldn't take the launch (busy, among others).
fn exit_code_of(handed: &Result<(), ForwardError>) -> i32 {
    match handed {
        Ok(()) => 0,
        Err(ForwardError::NoAnswer(_)) => 3,
        Err(_) => 1,
    }
}

/// Whether the running Files takes a later launch now: one whose work waits for the
/// window in front (`--run`, `--open-tab`, `--select`, a link) only while fewer than
/// PENDING_MAX wait. Refused, it is answered "busy" and exits with 1 (13A second round,
/// Y8); any other launch is always taken, so a plain `files` still brings a window.
pub fn admits(pending: &crate::commands::links::PendingLinks, request: &LaunchRequest) -> bool {
    let args = std::iter::once("files".to_owned()).chain(request.args.iter().cloned());
    let cli = <Cli as clap::Parser>::try_parse_from(args).unwrap_or_default();
    let waits = matches!(
        launch_action(&cli),
        LaunchAction::RunCommand { .. }
            | LaunchAction::OpenTab(_)
            | LaunchAction::Select(_)
            | LaunchAction::OpenLink(_)
            | LaunchAction::OpenLinkPrompt(_)
    );
    !waits || pending.has_room()
}

/// `--exit` while Files holds Win+E or folder opening: says they stay with Files.
pub fn warn_on_exit() {
    if let Some(warning) = crate::cli::exit_warning(crate::commands::explorer::takeover_is_on()) {
        crate::cli::CliIo::out(&mut crate::cli::ConsoleIo::default(), warning);
    }
}

/// The running instance takes a later launch and does what it asks; a different copy of
/// Files is asked about first.
pub fn take_launch(app: &tauri::AppHandle, request: LaunchRequest) {
    let notice = files_ipc::stale_notice(
        (&own_exe(), env!("CARGO_PKG_VERSION")),
        (&request.exe_path, &request.version),
    );
    let Some(message) = notice else {
        perform(app, &request);
        return;
    };
    let state = app.state::<AppState>();
    *state
        .stale_launch
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(request);
    // One window asks, chosen once and brought forward (review H6): two asking at once
    // would let Keep in one empty the launch Switch in the other wanted.
    let asked = StaleCopy { message };
    let sent = match crate::window::asking_window(app) {
        Some(window) => {
            crate::window::bring_window_forward(&window);
            asked.emit_to(app, window.label())
        }
        None => asked.emit(app),
    };
    if let Err(e) = sent {
        tracing::warn!(error = %e, "the windows weren't told of a different copy of Files");
    }
}

/// Does what a launch asks: brings Files forward, opens a window, or quits.
pub fn perform(app: &tauri::AppHandle, request: &LaunchRequest) {
    // A later launch parsed its arguments before handing them over.
    let args = std::iter::once("files".to_owned()).chain(request.args.iter().cloned());
    let cli = <Cli as clap::Parser>::try_parse_from(args).unwrap_or_default();
    match launch_action(&cli) {
        LaunchAction::Front => crate::window::show_files(app),
        LaunchAction::NewWindow(folder) => {
            let folder = folder.map(|f| resolve_folder(&f, Path::new(&request.cwd)));
            open_window_at(app, folder.as_deref());
        }
        LaunchAction::WinE => open_win_e_window(app),
        LaunchAction::OpenLink(uri) => crate::commands::links::open_link(app, &uri),
        LaunchAction::OpenViewer(file) => {
            let file = resolve_folder(&file, Path::new(&request.cwd));
            crate::commands::viewer::open_viewer(app, Path::new(&file), None);
        }
        LaunchAction::OpenText(file) => {
            let file = resolve_folder(&file, Path::new(&request.cwd));
            crate::commands::editor::open_in_editor(app, vec![file]);
        }
        LaunchAction::OpenPdf(file) => {
            let file = resolve_folder(&file, Path::new(&request.cwd));
            crate::commands::readers::open_reader(
                app,
                crate::commands::readers::ReaderKind::Pdf,
                Path::new(&file),
                None,
            );
        }
        LaunchAction::OpenBook(file) => {
            let file = resolve_folder(&file, Path::new(&request.cwd));
            crate::commands::readers::open_reader(
                app,
                crate::commands::readers::ReaderKind::Book,
                Path::new(&file),
                None,
            );
        }
        LaunchAction::OpenLinkPrompt(id) => crate::commands::links::hand_to_front(
            app,
            crate::commands::links::LinkAnswer::ConnectLink { id },
        ),
        LaunchAction::Tray(action) => crate::commands::tray::tray_launch(app, action),
        LaunchAction::Update => crate::updates::update_now(app),
        LaunchAction::Quit => {
            crate::commands::tray::begin_quit(&app.state::<AppState>().tray_exit, false);
            quit(app);
        }
        // B-37: Files' own windows first (only a reader may be open), then the window in
        // front takes the command or the tab as it takes a files-app link.
        LaunchAction::RunCommand { id, args } => {
            crate::window::show_files(app);
            crate::commands::links::hand_to_front(
                app,
                crate::cli::run_answer(&id, args.as_deref()),
            );
        }
        LaunchAction::OpenTab(path) => {
            let path = resolve_folder(&path, Path::new(&request.cwd));
            crate::window::show_files(app);
            crate::commands::links::hand_to_front(
                app,
                crate::cli::open_tab_answer(Path::new(&path)),
            );
        }
        LaunchAction::Select(path) => {
            let path = resolve_folder(&path, Path::new(&request.cwd));
            crate::window::show_files(app);
            crate::commands::links::hand_to_front(app, crate::cli::select_answer(Path::new(&path)));
        }
    }
}

/// Win+E, from the stub or the tray: a Files window at `[explorer] win_e_folder`, or at
/// home. When Win+E is Explorer's again but the tray still holds it (until Explorer
/// restarts), Explorer's own window.
pub fn open_win_e_window(app: &tauri::AppHandle) {
    let explorer = app.state::<AppState>().settings.config().explorer.clone();
    if explorer.win_e_opens == files_settings::WinEOpens::Explorer {
        // A place, never bare explorer.exe: that goes through the Win+E verb takeover
        // replaced, and would come straight back here.
        if let Err(e) = std::process::Command::new("explorer.exe")
            .arg(THIS_PC)
            .spawn()
        {
            tracing::warn!(error = %e, "Explorer didn't start for Win+E");
        }
        return;
    }
    open_window_at(app, win_e_folder(&explorer).as_deref());
}

/// This PC, where Win+E opens Explorer from Files.
const THIS_PC: &str = "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}";

/// The folder Files' Win+E opens: `[explorer] win_e_folder`, or None for home.
pub fn win_e_folder(explorer: &files_settings::ExplorerConfig) -> Option<String> {
    let folder = explorer.win_e_folder.trim();
    (!folder.eq_ignore_ascii_case("home") && !folder.is_empty()).then(|| folder.to_owned())
}

/// One window tab with `folder` in its left pane (home when None).
pub fn layout_at(folder: Option<&str>) -> WindowLayoutDto {
    WindowLayoutDto {
        tabs: vec![LayoutDto {
            frame: FrameState::default(),
            panes: vec![
                folder.map_or_else(PaneState::default, PaneState::at),
                PaneState::default(),
            ],
        }],
        active: 0,
    }
}

/// A new window, at `folder` in its left pane when given (Explorer opens a window per
/// folder, and so does Files when handed one), cascaded from the front window.
pub fn open_window_at(app: &tauri::AppHandle, folder: Option<&str>) {
    // The Diagnostics page times the open from here to the window's first paint.
    let asked_at = std::time::Instant::now();
    let state = app.state::<AppState>();
    let place = crate::window::cascaded_place(app);
    let label = state.windows.open(layout_at(folder), place.clone());
    crate::diagnostics::opening(&state, &label, asked_at);
    let look = state.settings.config().look.clone();
    if let Err(e) = crate::window::build_window(app, &label, &look, place.as_ref()) {
        state.windows.forget(&label);
        tracing::warn!(error = %e, "the window a launch asked for didn't open");
    }
}

/// Quits as Exit does: a running recording asks first, then running jobs, an editor's
/// unsaved changes or a terminal's running program; one window asks, chosen once.
pub fn quit(app: &tauri::AppHandle) {
    quit_from(app, None);
}

/// `quit`, asked in `asking` when a window asked already (Stop it and exit's follow-up
/// goes to the window that showed exit.ask), else in the window chosen once and brought
/// forward (review H3).
pub fn quit_from(app: &tauri::AppHandle, asking: Option<&str>) {
    let state = app.state::<AppState>();
    if crate::commands::app::ask_if_recording(app, &state, asking) {
        return;
    }
    let busy = crate::commands::app::busy(&state);
    let confirmed = state.quit_anyway.load(Ordering::SeqCst);
    if !crate::commands::app::asks_before_quitting(true, busy, confirmed) {
        app.exit(0);
        return;
    }
    let window = match asking {
        Some(label) => app.get_webview_window(label),
        None => {
            let chosen = crate::window::asking_window(app);
            if let Some(window) = &chosen {
                crate::window::bring_window_forward(window);
            }
            chosen
        }
    };
    let asked = crate::commands::app::quit_question(busy);
    // One window asks, as exit.ask does: every window can show it.
    let sent = match window {
        Some(window) => asked.emit_to(app, window.label()),
        None => asked.emit(app),
    };
    if let Err(e) = sent {
        tracing::warn!(error = %e, "the windows weren't asked before quitting");
    }
}

/// Keep: this Files does what the copy launched asked.
#[tauri::command]
pub fn instance_keep(app: tauri::AppHandle, state: tauri::State<'_, AppState>) {
    let pending = state
        .stale_launch
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    if let Some(request) = pending {
        perform(&app, &request);
    }
}

/// Why Switch waits: quitting would stop `jobs` still running, or cut a `recording` short
/// (B-C1).
pub fn switch_refusal(jobs: usize, recording: bool) -> Option<&'static str> {
    if jobs > 0 {
        return Some("Jobs are still running. Let them finish, or cancel them, then switch.");
    }
    recording.then_some("A recording is running. Stop it, then switch.")
}

/// What Switch does now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwitchStep {
    /// Refused, and why (`switch_refusal`).
    Refused(&'static str),
    /// Exit's quit question first: quitting would lose the editor's unsaved text or end
    /// programs running in terminals. Nothing switches until Quit anyway.
    Asks(crate::commands::app::Busy),
    /// This Files quits, and the copy launched starts.
    Switches,
}

/// What Switch does while `busy` and a `recording` runs, Quit anyway `confirmed` or not.
/// Jobs and a recording refuse it, as a switch armed before a refused quit would start the
/// other copy at a later Exit; the editor's unsaved text and running programs ask first.
pub fn switch_step(
    busy: crate::commands::app::Busy,
    recording: bool,
    confirmed: bool,
) -> SwitchStep {
    if let Some(refusal) = switch_refusal(busy.jobs, recording) {
        return SwitchStep::Refused(refusal);
    }
    if crate::commands::app::asks_before_quitting(true, busy, confirmed) {
        return SwitchStep::Asks(busy);
    }
    SwitchStep::Switches
}

#[derive(Debug, serde::Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SwitchRequest {
    /// Quit anyway was chosen in Exit's question: unsaved text and programs go.
    pub quit_anyway: bool,
}

/// Switch: the copy just launched starts once this one has quit. Refused while jobs or a
/// recording run, since quitting would stop them. While the editor holds unsaved text, a
/// terminal runs a program or a PDF holds ink not saved yet, Exit's quit question comes
/// back to be asked, and nothing is switched until Quit anyway calls again (the readers
/// save their ink first); Cancel leaves everything as it was. Off the main thread, which
/// the readers' answers come through.
#[tauri::command(async)]
pub fn instance_switch(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    request: SwitchRequest,
) -> Result<Option<crate::commands::app::QuitAsked>, IpcError> {
    // Switch quits this Files, and not from the tray's Exit.
    crate::commands::tray::begin_quit(&state.tray_exit, false);
    let step = switch_step(
        crate::commands::app::busy(&state),
        crate::commands::app::recording_runs(&state),
        request.quit_anyway,
    );
    match step {
        SwitchStep::Refused(why) => return Err(IpcError::new(ErrorCode::Invalid, why)),
        SwitchStep::Asks(busy) => return Ok(Some(crate::commands::app::quit_question(busy))),
        SwitchStep::Switches => {}
    }
    let pending = state
        .stale_launch
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    let Some(next) = pending else {
        return Ok(None);
    };
    *state
        .switch_to
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(next);
    crate::commands::readers::save_ink_before_quitting(&app);
    tracing::info!("switching to the copy of Files just launched");
    app.exit(0);
    Ok(None)
}

/// At exit, after Switch: lets go of the instance, then starts the copy launched with the
/// arguments it was given.
pub fn finish_switch(state: &AppState) {
    let Some(next) = state
        .switch_to
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
    else {
        return;
    };
    drop(
        state
            .instance
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take(),
    );
    let mut command = std::process::Command::new(&next.exe_path);
    command.args(&next.args);
    if Path::new(&next.cwd).is_dir() {
        command.current_dir(&next.cwd);
    }
    if let Err(e) = command.spawn() {
        tracing::warn!(error = %e, exe = %next.exe_path, "the copy switched to didn't start");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_launch_that_waits_for_a_window_is_refused_once_too_many_wait() {
        // 13A second round, Y8: a script launching `files --run` in a loop while no window
        // takes them is told so (exit 1); a plain launch still brings a window.
        use crate::commands::links::{LinkAnswer, PENDING_MAX, PendingLinks};
        let launch = |args: &[&str]| LaunchRequest {
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            cwd: r"C:\".to_owned(),
            exe_path: String::new(),
            version: String::new(),
        };
        let run = launch(&["--run", "frame.view.tiles"]);
        let pending = PendingLinks::default();
        assert!(admits(&pending, &run));
        for _ in 0..PENDING_MAX {
            pending.push(LinkAnswer::Notice {
                message: String::new(),
            });
        }
        assert!(!admits(&pending, &run), "--run waits for a window");
        assert!(!admits(&pending, &launch(&["--open-tab", r"C:\x"])));
        assert!(admits(&pending, &launch(&[])), "a plain launch");
        assert_eq!(exit_code_of(&Err(ForwardError::Busy)), 1);
        assert_eq!(exit_code_of(&Err(ForwardError::NoAnswer(ANSWER_WITHIN))), 3);
        assert_eq!(exit_code_of(&Ok(())), 0);
    }

    #[test]
    fn switching_waits_for_jobs_and_for_a_recording() {
        // Switching quits this Files and its helper: a recording would be cut short
        // (B-C1), as jobs would.
        assert_eq!(switch_refusal(0, false), None);
        assert_eq!(
            switch_refusal(2, false),
            Some("Jobs are still running. Let them finish, or cancel them, then switch.")
        );
        assert_eq!(
            switch_refusal(0, true),
            Some("A recording is running. Stop it, then switch.")
        );
    }

    #[test]
    fn switching_asks_what_exit_asks_about_unsaved_text_and_running_programs() {
        use crate::commands::app::Busy;
        let unsaved = Busy {
            unsaved: true,
            ..Busy::default()
        };
        let program = Busy {
            programs: 1,
            ..Busy::default()
        };
        // Exit's quit question first; nothing is switched until it's answered.
        assert_eq!(
            switch_step(unsaved, false, false),
            SwitchStep::Asks(unsaved)
        );
        assert_eq!(
            switch_step(program, false, false),
            SwitchStep::Asks(program)
        );
        // Quit anyway: the switch goes ahead.
        assert_eq!(switch_step(unsaved, false, true), SwitchStep::Switches);
        assert_eq!(switch_step(program, false, true), SwitchStep::Switches);
        // Jobs and a recording still refuse it, Quit anyway or not: either may have
        // started while the question was up.
        // A PDF's ink not saved yet asks too (review H1).
        let ink = Busy {
            ink: 1,
            ..Busy::default()
        };
        assert_eq!(switch_step(ink, false, false), SwitchStep::Asks(ink));
        let jobs = Busy {
            jobs: 2,
            unsaved: true,
            programs: 0,
            ink: 0,
        };
        assert_eq!(
            switch_step(jobs, false, true),
            SwitchStep::Refused(
                "Jobs are still running. Let them finish, or cancel them, then switch."
            )
        );
        assert_eq!(
            switch_step(program, true, true),
            SwitchStep::Refused("A recording is running. Stop it, then switch.")
        );
        assert_eq!(
            switch_step(Busy::default(), false, false),
            SwitchStep::Switches
        );
    }

    #[test]
    fn a_chosen_data_folder_is_an_instance_of_its_own() {
        let usual = Path::new(r"C:\Users\me\.files");
        assert_eq!(instance_role(None, usual), "main");
        assert_eq!(
            instance_role(Some("  "), usual),
            "main",
            "a blank FILES_HOME is no choice"
        );
        let scratch = instance_role(Some(r"D:\scratch"), Path::new(r"D:\scratch"));
        assert!(
            scratch.starts_with("main-") && scratch.len() == "main-".len() + 8,
            "{scratch}"
        );
        assert_eq!(
            scratch,
            instance_role(Some(r"d:\SCRATCH"), Path::new(r"d:\SCRATCH")),
            "one folder, however it's spelled"
        );
        assert_ne!(
            scratch,
            instance_role(Some(r"D:\other"), Path::new(r"D:\other"))
        );
    }
}
