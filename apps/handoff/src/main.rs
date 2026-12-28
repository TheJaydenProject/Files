//! files-open.exe, the handoff stub (DESIGN §7.11, §9.3, B-4). Explorer runs it for Win+E
//! and folder opening while Files has taken them over. It hands the work to the files.exe
//! the undo record names, or, when that's gone, opens Explorer and gives everything back.
//!
//! It must stay tiny (about 200 KB, windows-sys only), so unlike every other crate but
//! files-win it makes Win32 calls itself, each with a SAFETY comment.
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod decide;
mod undo;

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use decide::{Action, decide, explorer_target, falls_back, shell_arg};

/// CREATE_NO_WINDOW: the stub's helpers show no console.
const NO_WINDOW: u32 = 0x0800_0000;
/// ASFW_ANY: whatever this launch opens may come to the front, as Explorer would have.
const ASFW_ANY: u32 = u32::MAX;
/// How long the stub watches the files.exe it handed the work to: longer than a launch
/// waits for Files' answer (5 s), so a launch nobody answered still opens in Explorer.
const WATCH_FOR: Duration = Duration::from_secs(6);

fn main() {
    let arg = std::env::args_os()
        .nth(1)
        .map(|arg| shell_arg(&arg.to_string_lossy()))
        .unwrap_or_default();
    let files = undo::text(undo::RECORD, "files").map(PathBuf::from);
    // SAFETY: a plain call; when it fails, the window opened just doesn't come forward.
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(ASFW_ANY);
    }
    match decide(&arg, files.as_deref(), &|path| path.exists()) {
        Action::ExplorerNamespace => open_explorer(&arg),
        Action::ForwardToFiles(files) => forward(&files, &arg),
        Action::RestoreAndExplorer => {
            let stub = undo::text(undo::RECORD, "stub");
            // Restored first, so Explorer opening finds its own verbs again.
            undo::restore("");
            open_explorer(explorer_target(&arg));
            tell("Files wasn't found, so Explorer is back.");
            if let Some(stub) = stub {
                delete_later(&stub);
            }
        }
    }
}

/// Explorer opens `target`.
fn open_explorer(target: &str) {
    let _ = Command::new("explorer.exe")
        .raw_arg(format!("\"{}\"", target.trim_matches('"')))
        .spawn();
}

/// Files takes it: a folder as it is; Win+E as --win-e, which opens Files' Win+E folder.
/// When that files.exe ends without taking it (Files didn't answer), Explorer opens it.
fn forward(files: &Path, arg: &str) {
    let mut main = Command::new(files);
    if arg == "--wine" {
        main.arg("--win-e");
    } else {
        main.arg(arg);
    }
    let Ok(mut child) = main.spawn() else {
        return open_explorer(explorer_target(arg));
    };
    let deadline = Instant::now() + WATCH_FOR;
    while Instant::now() < deadline {
        match child.try_wait() {
            Ok(Some(status)) => {
                if falls_back(status.code()) {
                    open_explorer(explorer_target(arg));
                }
                return;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(_) => return,
        }
    }
}

/// Deletes the stub once it has ended. A path with `%` in it is left: cmd would read it
/// as a variable.
fn delete_later(stub: &str) {
    if stub.contains('%') {
        return;
    }
    let _ = Command::new("cmd.exe")
        .raw_arg(format!(
            "/c ping 127.0.0.1 -n 3 >nul & del /f /q \"{stub}\""
        ))
        .creation_flags(NO_WINDOW)
        .spawn();
}

/// A notification saying `message`, for six seconds.
fn tell(message: &str) {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{
        NIF_ICON, NIF_INFO, NIIF_INFO, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_MESSAGE, IDI_INFORMATION, LoadIconW,
        RegisterClassW, WNDCLASSW,
    };
    let class: Vec<u16> = "FilesOpenNote".encode_utf16().chain(Some(0)).collect();
    // SAFETY (whole block): a message-only window and a notification icon made, used and
    // removed here; every pointer is to a live local.
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let mut window_class: WNDCLASSW = std::mem::zeroed();
        window_class.lpfnWndProc = Some(DefWindowProcW);
        window_class.hInstance = instance;
        window_class.lpszClassName = class.as_ptr();
        RegisterClassW(&window_class);
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        );
        let mut data: NOTIFYICONDATAW = std::mem::zeroed();
        data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = hwnd;
        data.uID = 1;
        data.uFlags = NIF_ICON | NIF_INFO;
        data.hIcon = LoadIconW(std::ptr::null_mut(), IDI_INFORMATION);
        data.dwInfoFlags = NIIF_INFO;
        for (slot, unit) in data.szInfoTitle.iter_mut().zip("Files".encode_utf16()) {
            *slot = unit;
        }
        for (slot, unit) in data.szInfo.iter_mut().zip(message.encode_utf16().take(255)) {
            *slot = unit;
        }
        Shell_NotifyIconW(NIM_ADD, &data);
        std::thread::sleep(std::time::Duration::from_secs(6));
        Shell_NotifyIconW(NIM_DELETE, &data);
        DestroyWindow(hwnd);
    }
}
