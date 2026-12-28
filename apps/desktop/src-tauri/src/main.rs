#![forbid(unsafe_code)]
// No console window for people using Files; debug builds keep it so `tauri dev`
// shows the log output.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use files_desktop_lib::cli;

fn main() {
    let mut io = cli::ConsoleIo::default();
    let cli = match cli::parse_or_print(std::env::args_os(), &mut io) {
        Ok(cli) => cli,
        Err(code) => std::process::exit(code as i32),
    };
    // The elevated helper: no window, only its pipe (DESIGN §7.4).
    if cli.files_admin {
        std::process::exit(files_desktop_lib::run_admin_helper());
    }
    // The resident helper: the tray icon, no window (DESIGN §6.1).
    if cli.capture {
        std::process::exit(files_desktop_lib::run_capture_helper());
    }
    if cli.is_print_only() {
        std::process::exit(cli::run_cli(cli, &mut io) as i32);
    }
    files_desktop_lib::run(cli);
}
