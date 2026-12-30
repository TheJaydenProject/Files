//! The resident helper itself (DESIGN §6.1, `files.exe --capture`): Files' icon in the
//! notification area and no window; it holds the capture keys, reaches main over the
//! capture pipe, and starts a main when none is connected.

use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::time::Duration;

use files_win::{HotkeyChord, KeyHook, Tray, TrayPick, TrayQuitter};

use crate::conflicts::conflicts;
use crate::hotkeys::{self, CaptureKey, Chord, KeyBackend};
use crate::link::{HelperCalls, HelperEnd, TrayItem};
use crate::messages::{
    CaptureEvent, CaptureKind, CaptureRequest, CaptureSettings, KeysReport, RecordingState,
};
use crate::record::{Control, RecordForm, RecordingStats, record};
use crate::snip::{pick_recording, take_still};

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

/// The capture a key starts; recordings come with their own task.
pub fn request_for_key(key: CaptureKey) -> Option<CaptureRequest> {
    let kind = match key {
        CaptureKey::Screen => CaptureKind::Screen,
        CaptureKey::Window => CaptureKind::Window,
        CaptureKey::Region | CaptureKey::Snip => CaptureKind::Region,
        CaptureKey::RecordMp4 => CaptureKind::Mp4,
        CaptureKey::RecordGif => CaptureKind::Gif,
    };
    Some(CaptureRequest {
        kind,
        region: None,
        delay_ms: 0,
        size: None,
    })
}

/// The longest wait a request may ask for before its capture.
const LONGEST_DELAY_MS: u32 = 2_000;

/// Where captures are asked for, by keys and by main: one runs at a time, on the worker
/// thread; one asked for while another runs is dropped (a key held down, a double
/// press), except that asking for a recording while one runs stops it.
#[derive(Clone)]
struct Captures {
    requests: Arc<Mutex<mpsc::Sender<CaptureRequest>>>,
    busy: Arc<AtomicBool>,
    /// The running recording's controls, while one runs.
    recording: Arc<Mutex<Option<mpsc::Sender<Control>>>>,
}

impl Captures {
    fn ask(&self, request: CaptureRequest) {
        if self.busy.swap(true, Ordering::SeqCst) {
            if request.kind.is_recording() {
                self.stop_recording();
            }
            return;
        }
        if lock(&self.requests).send(request).is_err() {
            self.busy.store(false, Ordering::SeqCst);
        }
    }

    /// Stops the running recording, keeping it.
    fn stop_recording(&self) {
        if let Some(controls) = lock(&self.recording).as_ref() {
            let _ = controls.send(Control::Stop);
        }
    }
}

/// Runs the captures asked for, one after another, telling main how each ended; the
/// folder and recording settings are the ones in force as each starts.
fn run_captures(
    asked: mpsc::Receiver<CaptureRequest>,
    captures: Captures,
    end: HelperEnd,
    settings: Arc<Mutex<Pending>>,
) {
    std::thread::Builder::new()
        .name("captures".into())
        .spawn(move || {
            for request in asked {
                if request.delay_ms > 0 {
                    std::thread::sleep(Duration::from_millis(u64::from(
                        request.delay_ms.min(LONGEST_DELAY_MS),
                    )));
                }
                let now = lock(&settings).settings.clone();
                let ended = match request.kind {
                    CaptureKind::Mp4 => record_as(RecordForm::Mp4, &request, &now, &captures, &end),
                    CaptureKind::Gif => record_as(RecordForm::Gif, &request, &now, &captures, &end),
                    _ => take_still(&request, &now.folder),
                };
                let ended = match ended {
                    Ok(Some(done)) => Some(CaptureEvent::Done(done)),
                    Ok(None) => None,
                    Err(reason) => Some(CaptureEvent::Failed(reason)),
                };
                if let Some(ended) = ended {
                    end.send_capture(&ended);
                }
                captures.busy.store(false, Ordering::SeqCst);
            }
        })
        .ok();
}

/// A recording: picked (or given), then recorded until stopped; main hears while it runs.
fn record_as(
    form: RecordForm,
    request: &CaptureRequest,
    settings: &CaptureSettings,
    captures: &Captures,
    end: &HelperEnd,
) -> Result<Option<crate::messages::CaptureDone>, String> {
    let Some(target) = pick_recording(request, settings.follow_window)? else {
        return Ok(None);
    };
    let (controls, heard) = mpsc::channel();
    *lock(&captures.recording) = Some(controls.clone());
    end.send_recording(RecordingState {
        running: true,
        paused: false,
    });
    let mut stats = RecordingStats::default();
    let result = record(
        target,
        form,
        settings,
        heard,
        controls,
        &|paused| {
            end.send_recording(RecordingState {
                running: true,
                paused,
            });
        },
        &mut stats,
    );
    *lock(&captures.recording) = None;
    end.send_recording(RecordingState::default());
    result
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
    // Captures and the region picker count in physical pixels on every monitor.
    files_win::use_physical_pixels();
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
    let (requests, asked) = mpsc::channel();
    let captures = Captures {
        requests: Arc::new(Mutex::new(requests)),
        busy: Arc::new(AtomicBool::new(false)),
        recording: Arc::new(Mutex::new(None)),
    };
    let from_main = captures.clone();
    let stop_from_main = captures.clone();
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
            on_capture: Arc::new(move |request| from_main.ask(request)),
            on_stop_recording: Arc::new(move || stop_from_main.stop_recording()),
        },
    );
    let Ok(end) = served else {
        return 1;
    };
    run_captures(asked, captures.clone(), end.clone(), Arc::clone(&pending));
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
            TrayPick::Hotkey(id) => {
                if let Some(request) = WindowsKeys::key_of(id).and_then(request_for_key) {
                    captures.ask(request);
                }
                return;
            }
            TrayPick::Item(_) => return,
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

    /// The key registered under `id`, if it is a capture key's.
    fn key_of(id: i32) -> Option<CaptureKey> {
        let index = usize::try_from(id.checked_sub(FIRST_KEY_ID)?).ok()?;
        CaptureKey::ALL.get(index).copied()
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
        for key in CaptureKey::ALL {
            assert_eq!(WindowsKeys::key_of(WindowsKeys::id_of(key)), Some(key));
        }
        assert_eq!(WindowsKeys::key_of(1), None, "Win+E's id is the tray's");
        assert_eq!(WindowsKeys::key_of(106), None);
    }

    #[test]
    fn each_key_asks_for_its_capture() {
        let kind = |key| request_for_key(key).map(|r| (r.kind, r.region, r.delay_ms));
        assert_eq!(
            kind(CaptureKey::Screen),
            Some((CaptureKind::Screen, None, 0))
        );
        assert_eq!(
            kind(CaptureKey::Window),
            Some((CaptureKind::Window, None, 0))
        );
        assert_eq!(
            kind(CaptureKey::Region),
            Some((CaptureKind::Region, None, 0))
        );
        // Win+Shift+S snips a region, as the Snipping Tool's key does.
        assert_eq!(kind(CaptureKey::Snip), Some((CaptureKind::Region, None, 0)));
        assert_eq!(
            kind(CaptureKey::RecordMp4),
            Some((CaptureKind::Mp4, None, 0))
        );
        assert_eq!(
            kind(CaptureKey::RecordGif),
            Some((CaptureKind::Gif, None, 0))
        );
    }

    #[test]
    fn only_recordings_are_recordings() {
        assert!(CaptureKind::Mp4.is_recording());
        assert!(CaptureKind::Gif.is_recording());
        assert!(!CaptureKind::Region.is_recording());
    }
}
