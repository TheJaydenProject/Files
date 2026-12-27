#![forbid(unsafe_code)]
// No console window for people using Files; debug builds keep it so `tauri dev`
// shows the log output.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // The elevated helper: no window, only its pipe (DESIGN §7.4).
    if std::env::args().nth(1).as_deref() == Some("--files-admin") {
        std::process::exit(files_desktop_lib::run_admin_helper());
    }
    files_desktop_lib::run();
}
