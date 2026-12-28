//! The resident helper itself (DESIGN §6.1, `files.exe --capture`): Files' icon in the
//! notification area and no window; it reaches main over the capture pipe, and starts a
//! main when none is connected.

use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use files_win::{Tray, TrayPick, TrayQuitter};

use crate::link::{HelperEnd, TrayItem};

/// CREATE_NO_WINDOW, for a main started from the tray: no console behind it.
const NO_WINDOW: u32 = 0x0800_0000;

/// Which helper this is, and what it starts.
#[derive(Debug, Clone)]
pub struct HelperOptions {
    /// `capture` for the usual data folder (DESIGN §7.3), else `capture-<hash>`.
    pub role: String,
    pub pipe: String,
    pub files_exe: PathBuf,
    /// Hold Win+E from the start: takeover has the tray hold it, so Explorer ignores it
    /// and nothing else would answer it (at sign-in no main runs yet).
    pub hold_win_e: bool,
}

/// How long the helper waits for the taskbar at sign-in, a second at a time.
const TRAY_TRIES: u32 = 60;

/// Runs the helper until it's told to exit: its exit code.
pub fn run_helper(options: HelperOptions) -> i32 {
    // One helper per data folder: a second one ends at once.
    let mutex_name = format!(r"Local\io.github.thejaydenproject.files.{}", options.role);
    let Ok((_held, existed)) = files_win::create_named_mutex(&mutex_name) else {
        return 1;
    };
    if existed {
        return 0;
    }
    let menu = ["Show Files", "New window", "Exit Files"].map(String::from);
    // At sign-in the taskbar may not be up yet: the icon waits for it.
    let mut tries = 0;
    let tray = loop {
        match Tray::new("Files", menu.to_vec()) {
            Ok(tray) => break tray,
            Err(_) if tries < TRAY_TRIES => {
                tries += 1;
                std::thread::sleep(Duration::from_secs(1));
            }
            Err(_) => return 1,
        }
    };
    let quitter = tray.quitter();
    let served = HelperEnd::serve(
        &options.pipe,
        move || quitter.quit(),
        move |hold| quitter.hold_win_e(hold),
    );
    let Ok(end) = served else {
        return 1;
    };
    if options.hold_win_e {
        quitter.hold_win_e(true);
    }
    let mut holds_win_e = false;
    tray.run(|pick| {
        let item = match pick {
            TrayPick::Default | TrayPick::Item(0) => TrayItem::Show,
            TrayPick::Item(1) => TrayItem::NewWindow,
            TrayPick::Item(2) => TrayItem::Exit,
            TrayPick::WinE => TrayItem::WinE,
            TrayPick::WinEHeld(held) => {
                holds_win_e = held;
                end.send_held(held);
                return;
            }
            TrayPick::Item(_) => return,
        };
        if !end.send(item) {
            act_alone(item, &options, quitter, holds_win_e);
        }
    });
    0
}

/// No main is connected: the helper starts one, or for Exit Files ends itself, unless it
/// holds Win+E, which Explorer then doesn't answer.
fn act_alone(item: TrayItem, options: &HelperOptions, quitter: TrayQuitter, holds_win_e: bool) {
    let mut main = Command::new(&options.files_exe);
    main.creation_flags(NO_WINDOW);
    match item {
        TrayItem::Show => drop(main.spawn()),
        TrayItem::NewWindow => drop(main.arg("--new-window").spawn()),
        TrayItem::WinE => drop(main.arg("--win-e").spawn()),
        TrayItem::Exit if holds_win_e => {}
        TrayItem::Exit => quitter.quit(),
    }
}
