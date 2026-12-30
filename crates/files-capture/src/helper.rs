//! The resident helper itself (DESIGN §6.1, `files.exe --capture`): Files' icon in the
//! notification area and no window; it holds the capture keys, reaches main over the
//! capture pipe, and starts a main when none is connected.

use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use files_win::{HotkeyChord, KeyHook, Tray, TrayPick, TrayQuitter};

use crate::conflicts::conflicts;
use crate::hotkeys::{self, CaptureKey, Chord, KeyBackend};
use crate::link::{HelperCalls, HelperEnd, TrayItem};
use crate::messages::{CaptureSettings, KeysReport};

/// CREATE_NO_WINDOW, for a main started from the tray: no console behind it.
const NO_WINDOW: u32 = 0x0800_0000;
/// The first id a capture key registers under (Win+E is 1).
const FIRST_KEY_ID: i32 = 100;

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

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
    /// The capture settings to start with; main pushes newer ones when it connects.
    pub settings: CaptureSettings,
    /// Whether this helper takes the capture keys: only the everyday Files' helper does,
    /// so a test or portable copy with a data folder of its own never takes them.
    pub takes_keys: bool,
}

/// How long the helper waits for the taskbar at sign-in, a second at a time.
const TRAY_TRIES: u32 = 60;

/// The keys a helper takes under `settings`: none unless it `takes_keys` and the keys
/// are on; Win+Shift+S only with the snip switch.
pub fn wanted_keys(settings: &CaptureSettings, takes_keys: bool) -> Vec<CaptureKey> {
    if !takes_keys || !settings.keys {
        return Vec::new();
    }
    CaptureKey::ALL
        .into_iter()
        .filter(|key| *key != CaptureKey::Snip || settings.snip)
        .collect()
}

/// The settings to apply on the tray's thread, once it wakes.
struct Pending {
    settings: CaptureSettings,
    is_new: bool,
}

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
    let pending = Arc::new(Mutex::new(Pending {
        settings: options.settings.clone(),
        is_new: true,
    }));
    let pushed = Arc::clone(&pending);
    let served = HelperEnd::serve(
        &options.pipe,
        HelperCalls {
            on_exit: Arc::new(move || quitter.quit()),
            on_hold: Arc::new(move |hold| quitter.hold_win_e(hold)),
            // Keys are tied to the thread that registers them: the tray's applies them.
            on_settings: Arc::new(move |settings| {
                *lock(&pushed) = Pending {
                    settings,
                    is_new: true,
                };
                quitter.wake();
            }),
        },
    );
    let Ok(end) = served else {
        return 1;
    };
    if options.hold_win_e {
        quitter.hold_win_e(true);
    }
    let mut keys = WindowsKeys::new(quitter.window());
    // The settings it started with, applied once the tray's thread runs its messages.
    quitter.wake();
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
            TrayPick::Wake => {
                let settings = {
                    let mut pending = lock(&pending);
                    if !pending.is_new {
                        return;
                    }
                    pending.is_new = false;
                    pending.settings.clone()
                };
                let wanted = wanted_keys(&settings, options.takes_keys);
                let found = if wanted.is_empty() {
                    Vec::new()
                } else {
                    conflicts()
                };
                let status = hotkeys::register(&mut keys, &wanted, &found);
                end.send_keys(&KeysReport {
                    held: status.held,
                    failed: status.failed,
                    conflicts: found,
                });
                return;
            }
            // The captures themselves arrive with Task 9.2.
            TrayPick::Hotkey(_) | TrayPick::Item(_) => return,
        };
        if !end.send(item) {
            act_alone(item, &options, quitter, holds_win_e);
        }
    });
    keys.unregister_all();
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

/// The capture keys as Windows holds them: RegisterHotKey on the tray's window, and a
/// keyboard hook for PrtSc chords another holder keeps. Used on the tray's thread only.
struct WindowsKeys {
    window: isize,
    registered: Vec<i32>,
    hook: Option<KeyHook>,
}

impl WindowsKeys {
    fn new(window: isize) -> WindowsKeys {
        WindowsKeys {
            window,
            registered: Vec::new(),
            hook: None,
        }
    }

    /// The id `key` registers under.
    fn id_of(key: CaptureKey) -> i32 {
        let index = CaptureKey::ALL
            .iter()
            .position(|k| *k == key)
            .unwrap_or_default();
        FIRST_KEY_ID + i32::try_from(index).unwrap_or_default()
    }

    fn chord(key: CaptureKey, chord: Chord) -> HotkeyChord {
        HotkeyChord {
            id: WindowsKeys::id_of(key),
            modifiers: chord.modifiers,
            vk: chord.vk,
        }
    }
}

impl KeyBackend for WindowsKeys {
    fn register(&mut self, key: CaptureKey, chord: Chord) -> bool {
        let chord = WindowsKeys::chord(key, chord);
        let held = files_win::register_hotkey(self.window, chord);
        if held {
            self.registered.push(chord.id);
        }
        held
    }

    fn unregister_all(&mut self) {
        for id in self.registered.drain(..) {
            files_win::unregister_hotkey(self.window, id);
        }
        // Dropping the hook removes it.
        self.hook = None;
    }

    fn hook(&mut self, keys: &[(CaptureKey, Chord)]) -> bool {
        let chords = keys
            .iter()
            .map(|(key, chord)| WindowsKeys::chord(*key, *chord))
            .collect();
        self.hook = KeyHook::install(self.window, chords).ok();
        self.hook.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_everyday_helper_takes_the_keys() {
        let on = CaptureSettings::default();
        let five = CaptureKey::ALL[..5].to_vec();
        assert_eq!(wanted_keys(&on, true), five);
        assert_eq!(
            wanted_keys(&on, false),
            [],
            "a data folder of its own: no keys"
        );
        let off = CaptureSettings {
            keys: false,
            ..CaptureSettings::default()
        };
        assert_eq!(wanted_keys(&off, true), []);
        let snip = CaptureSettings {
            snip: true,
            ..CaptureSettings::default()
        };
        assert_eq!(wanted_keys(&snip, true), CaptureKey::ALL.to_vec());
        let snip_off = CaptureSettings {
            snip: true,
            keys: false,
            ..CaptureSettings::default()
        };
        assert_eq!(wanted_keys(&snip_off, true), [], "keys off takes snip too");
    }

    #[test]
    fn each_key_registers_under_an_id_of_its_own() {
        let ids: Vec<i32> = CaptureKey::ALL
            .iter()
            .map(|k| WindowsKeys::id_of(*k))
            .collect();
        assert_eq!(ids, [100, 101, 102, 103, 104, 105]);
    }
}
