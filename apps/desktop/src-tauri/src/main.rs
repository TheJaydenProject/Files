#![forbid(unsafe_code)]
// No console window for people using Files; debug builds keep it so `tauri dev`
// shows the log output.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    files_desktop_lib::run();
}
