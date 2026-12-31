//! The resident helper itself (DESIGN §6.1, `files.exe --capture`): Files' icon in the
//! notification area and no window; it holds the capture keys, reaches main over the
//! capture pipe, and starts a main when none is connected.

use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::time::{Duration, Instant};

use files_win::{HotkeyChord, KeepAwake, KeyHook, Tray, TrayMenu, TrayPick, TrayQuitter};

use crate::conflicts::conflicts;
use crate::hotkeys::{self, CaptureKey, Chord, KeyBackend};
use crate::link::{HelperCalls, HelperEnd, TrayItem};
use crate::messages::{
    CaptureDone, CaptureEvent, CaptureKind, CaptureRequest, CaptureSettings, KeysReport, LinkTray,
    RecordingState,
};
use crate::power::{KeepAwakeChoice, keeps_awake};
use crate::record::{Control, RecordForm, RecordingStats, record};
use crate::snip::{pick_recording, take_still};
use crate::tray::{TrayChoice, TrayView, tray_choice, tray_menu};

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

/// The keys a helper takes under `settings`: none unless it `takes_keys`; the PrtSc keys
/// with the keys on, and Win+Shift+S with the snip switch whatever the keys do, since
/// Explorer no longer answers it while S is in DisabledHotkeys (A-5).
pub fn wanted_keys(settings: &CaptureSettings, takes_keys: bool) -> Vec<CaptureKey> {
    if !takes_keys {
        return Vec::new();
    }
    CaptureKey::ALL
        .into_iter()
        .filter(|key| {
            if *key == CaptureKey::Snip {
                settings.snip
            } else {
                settings.keys
            }
        })
        .collect()
}

/// What the helper does about a tray pick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reaction {
    /// A tray choice: main's when one is connected, else done alone.
    Tray(TrayItem),
    /// The tray's Keep awake, turned on or off: the helper's own.
    KeepAwake(bool),
    /// Whether the tray holds Win+E now: main hears.
    Held(bool),
    /// Apply the capture settings: new ones main pushed, or the same `again` once a new
    /// taskbar is up (Explorer restarted), when keys the old Explorer held may be free.
    ApplySettings {
        again: bool,
    },
    /// A capture key (its id) was pressed.
    Key(i32),
    /// Windows is ending the session: a recording is kept, then the helper ends.
    EndSession,
    Nothing,
}

/// The helper's reaction to `pick`.
pub fn reaction(pick: TrayPick) -> Reaction {
    match pick {
        TrayPick::Default => Reaction::Tray(TrayItem::Show),
        TrayPick::Item(key) => match tray_choice(&key) {
            Some(TrayChoice::Main(item)) => Reaction::Tray(item),
            Some(TrayChoice::KeepAwake(on)) => Reaction::KeepAwake(on),
            None => Reaction::Nothing,
        },
        TrayPick::WinE => Reaction::Tray(TrayItem::WinE),
        TrayPick::WinEHeld(held) => Reaction::Held(held),
        TrayPick::Wake => Reaction::ApplySettings { again: false },
        TrayPick::TaskbarCreated => Reaction::ApplySettings { again: true },
        TrayPick::Hotkey(id) => Reaction::Key(id),
        TrayPick::EndSession => Reaction::EndSession,
    }
}

/// What main last said of Link, and what it asked meanwhile, for the tray's thread.
#[derive(Default)]
struct LinkNow {
    link: LinkTray,
    has_main: bool,
    /// Main asked for Keep awake on or off (`awake.set`).
    awake_asked: Option<bool>,
}

/// The tray's Keep awake and the power request it holds, on the tray's thread.
#[derive(Default)]
struct Awake {
    choice: KeepAwakeChoice,
    held: Option<KeepAwake>,
}

impl Awake {
    /// Turns the tray's Keep awake on for `hours` (0: until turned off), or off. When its
    /// hours end, the tray's thread wakes to let it go. SIMPLIFICATION: a sleeping thread
    /// per turn; one turned off early only wakes the tray for nothing.
    fn turn(&mut self, on: bool, hours: u32, quitter: TrayQuitter) {
        let now = Instant::now();
        self.choice = if on {
            KeepAwakeChoice::on(hours, now)
        } else {
            KeepAwakeChoice::Off
        };
        if let Some(end) = self.choice.ends_at() {
            std::thread::spawn(move || {
                std::thread::sleep(end.saturating_duration_since(Instant::now()));
                quitter.wake();
            });
        }
    }

    /// Takes in what came since (main's ask, its hours running out, server mode), holds or
    /// lets go of the power request, and shows it all in the menu.
    fn refresh(
        &mut self,
        link_now: &Mutex<LinkNow>,
        menu: &TrayMenu,
        can_blank: bool,
        quitter: TrayQuitter,
    ) {
        let (link, has_main, asked) = {
            let mut now = lock(link_now);
            (now.link.clone(), now.has_main, now.awake_asked.take())
        };
        if let Some(on) = asked {
            self.turn(on, link.awake_hours, quitter);
        }
        let now = Instant::now();
        if !self.choice.holds(now) {
            self.choice = KeepAwakeChoice::Off;
        }
        let wanted = keeps_awake(
            self.choice,
            now,
            has_main && link.serve,
            link.awake_with_server,
        );
        if wanted != self.held.is_some() {
            self.held = if wanted {
                KeepAwake::new("Files keeps this PC awake").ok()
            } else {
                None
            };
        }
        menu.set(tray_menu(&TrayView {
            link: &link,
            has_main,
            awake: self.choice != KeepAwakeChoice::Off,
            can_blank,
        }));
    }
}

/// How long an exit waits for a recording to be finished and kept, as main's "Stop it and
/// exit" does.
const EXIT_WAIT: Duration = Duration::from_secs(15);
/// How long the end of the session waits: Windows ends the program a few seconds after.
const END_SESSION_WAIT: Duration = Duration::from_secs(4);
/// What main hears when a capture it asked for can't start now.
const BUSY: &str = "Another capture is running. Try again once it ends.";
/// What main hears when a capture failed in a way Files didn't foresee.
const UNEXPECTED: &str = "The capture stopped unexpectedly.";

/// Whether File Explorer may still hold Win+Shift+S, read from DisabledHotkeys, when that
/// was last written, and when the shell's Explorer started (B-9).
fn explorer_holds_snip() -> bool {
    const ADVANCED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
    let s_taken = files_win::hkcu_get(ADVANCED, "DisabledHotkeys")
        .ok()
        .flatten()
        .and_then(|value| value.as_text())
        .is_some_and(|letters| letters.to_ascii_uppercase().contains('S'));
    hotkeys::explorer_may_hold_snip(
        s_taken,
        files_win::shell_started(),
        files_win::hkcu_key_written(ADVANCED),
    )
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

/// Who asks for a capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asker {
    /// A capture key: a repeat or a double press is dropped quietly.
    Key,
    /// Main (a palette command): told when it can't start now.
    Main,
}

/// What became of a capture asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    Taken,
    /// A recording was asked for while one runs: it stopped (and is kept).
    StoppedRecording,
    Dropped,
    Busy,
}

/// Where captures are asked for, by keys and by main: one runs at a time, on the worker
/// thread; one asked for while another runs is dropped (a key held down, a double press)
/// or, for main, answered busy; asking for a recording while one runs stops it.
#[derive(Clone)]
struct Captures {
    requests: Arc<Mutex<mpsc::Sender<CaptureRequest>>>,
    busy: Arc<AtomicBool>,
    /// The running recording's controls, while one runs.
    recording: Arc<Mutex<Option<mpsc::Sender<Control>>>>,
}

impl Captures {
    fn ask(&self, request: CaptureRequest, asker: Asker) -> Asked {
        let refused = match asker {
            Asker::Key => Asked::Dropped,
            Asker::Main => Asked::Busy,
        };
        if self.busy.swap(true, Ordering::SeqCst) {
            if request.kind.is_recording() && lock(&self.recording).is_some() {
                self.stop_recording();
                return Asked::StoppedRecording;
            }
            return refused;
        }
        if lock(&self.requests).send(request).is_err() {
            self.busy.store(false, Ordering::SeqCst);
            return refused;
        }
        Asked::Taken
    }

    /// Stops the running recording, keeping it.
    fn stop_recording(&self) {
        if let Some(controls) = lock(&self.recording).as_ref() {
            let _ = controls.send(Control::Stop);
        }
    }

    /// Every exit's last step (A-1): stops a running recording, then waits at most
    /// `longest` for it to be finished and kept, and for any capture running to end and
    /// tell main. True when nothing runs now.
    fn finish_for_exit(&self, longest: Duration) -> bool {
        self.stop_recording();
        let until = std::time::Instant::now() + longest;
        while self.busy.load(Ordering::SeqCst) {
            if std::time::Instant::now() >= until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        true
    }
}

/// One capture as the captures thread runs it.
type Runner = dyn Fn(
        &CaptureRequest,
        &CaptureSettings,
        &Captures,
        &HelperEnd,
    ) -> Result<Option<CaptureDone>, String>
    + Send
    + Sync;

/// Runs the captures asked for, one after another, telling main how each ended; the
/// folder and recording settings are the ones in force as each starts.
fn run_captures(
    asked: mpsc::Receiver<CaptureRequest>,
    captures: Captures,
    end: HelperEnd,
    settings: Arc<Mutex<Pending>>,
) {
    run_captures_with(
        asked,
        captures,
        end,
        settings,
        Arc::new(|request, now, captures, end| match request.kind {
            CaptureKind::Mp4 => record_as(RecordForm::Mp4, request, now, captures, end),
            CaptureKind::Gif => record_as(RecordForm::Gif, request, now, captures, end),
            _ => take_still(request, &now.folder),
        }),
    );
}

/// `run_captures` through `runner`. A fault inside a capture never ends the thread: every
/// later capture would be dropped, and main would believe a recording still runs, so busy
/// clears and main hears both (A-M12).
fn run_captures_with(
    asked: mpsc::Receiver<CaptureRequest>,
    captures: Captures,
    end: HelperEnd,
    settings: Arc<Mutex<Pending>>,
    runner: Arc<Runner>,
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
                let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    runner(&request, &now, &captures, &end)
                }));
                let ended = match ran {
                    Ok(Ok(Some(done))) => Some(CaptureEvent::Done(done)),
                    Ok(Ok(None)) => None,
                    Ok(Err(reason)) => Some(CaptureEvent::Failed(reason)),
                    Err(_) => {
                        *lock(&captures.recording) = None;
                        end.send_recording(RecordingState::default());
                        Some(CaptureEvent::Failed(UNEXPECTED.to_owned()))
                    }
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
) -> Result<Option<CaptureDone>, String> {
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

/// The settings the helper starts with, for the tray's thread to apply once it runs;
/// what holds for the whole process holds now, not once main connects and pushes them
/// again (13A second round, Y4).
fn first_settings(options: &HelperOptions) -> Pending {
    apply_to_process(&options.settings);
    Pending {
        settings: options.settings.clone(),
        is_new: true,
    }
}

/// What of `settings` holds for every thread of the helper, not only the tray's: every
/// capture after this takes it (13A fix X32).
fn apply_to_process(settings: &CaptureSettings) {
    files_win::set_hdr_tonemap(settings.hdr_tonemap);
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
    let can_blank = files_win::can_blank();
    let first_menu = tray_menu(&TrayView {
        link: &LinkTray::default(),
        has_main: false,
        awake: false,
        can_blank,
    });
    // At sign-in the taskbar may not be up yet: the icon waits for it.
    let mut tries = 0;
    let tray = loop {
        match Tray::new("Files", first_menu.clone()) {
            Ok(tray) => break tray,
            Err(_) if tries < TRAY_TRIES => {
                tries += 1;
                std::thread::sleep(Duration::from_secs(1));
            }
            Err(_) => return 1,
        }
    };
    let quitter = tray.quitter();
    let menu = tray.menu();
    let link_now = Arc::new(Mutex::new(LinkNow::default()));
    let (linked, asked_awake, mains) = (
        Arc::clone(&link_now),
        Arc::clone(&link_now),
        Arc::clone(&link_now),
    );
    let pending = Arc::new(Mutex::new(first_settings(&options)));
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
                apply_to_process(&settings);
                *lock(&pushed) = Pending {
                    settings,
                    is_new: true,
                };
                quitter.wake();
            }),
            on_capture: Arc::new(move |request| {
                (from_main.ask(request, Asker::Main) == Asked::Busy).then(|| BUSY.to_owned())
            }),
            on_stop_recording: Arc::new(move || stop_from_main.stop_recording()),
            // Link's state and asks wait for the tray's thread, which owns the menu and
            // the power request.
            on_link: Arc::new(move |link| {
                lock(&linked).link = link;
                quitter.wake();
            }),
            on_awake: Arc::new(move |on| {
                lock(&asked_awake).awake_asked = Some(on);
                quitter.wake();
            }),
            on_main: Arc::new(move |is_there| {
                lock(&mains).has_main = is_there;
                quitter.wake();
            }),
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
    let (mut holds_win_e, mut holds_snip) = (false, false);
    let mut awake = Awake::default();
    tray.run(|pick| match reaction(pick) {
        Reaction::Tray(item) => {
            if !end.send(item.clone()) {
                act_alone(item, &options, quitter, holds_win_e || holds_snip);
            }
        }
        Reaction::KeepAwake(on) => {
            let hours = lock(&link_now).link.awake_hours;
            awake.turn(on, hours, quitter);
            awake.refresh(&link_now, &menu, can_blank, quitter);
        }
        Reaction::Held(held) => {
            holds_win_e = held;
            end.send_held(held);
        }
        Reaction::ApplySettings { again } => {
            awake.refresh(&link_now, &menu, can_blank, quitter);
            let settings = {
                let mut pending = lock(&pending);
                if !pending.is_new && !again {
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
            let explorer_may_hold = wanted.contains(&CaptureKey::Snip) && explorer_holds_snip();
            let status = hotkeys::register(&mut keys, &wanted, &found, explorer_may_hold);
            holds_snip = status.held.contains(&CaptureKey::Snip);
            end.send_keys(&KeysReport {
                held: status.held,
                failed: status.failed,
                conflicts: found,
            });
        }
        Reaction::Key(id) => {
            if let Some(request) = WindowsKeys::key_of(id).and_then(request_for_key) {
                captures.ask(request, Asker::Key);
            }
        }
        Reaction::EndSession => {
            // Windows ends the program soon after this returns: the recording is kept
            // first, and the keys go before the wait, since a hook on a thread that waits
            // slows every key press.
            keys.unregister_all();
            captures.finish_for_exit(END_SESSION_WAIT);
            quitter.quit();
        }
        Reaction::Nothing => {}
    });
    // Every exit ends here (main's, Exit Files with no main, the session's end): the keys
    // go, then a running recording is finished and kept (A-1); Keep awake lets go last.
    keys.unregister_all();
    captures.finish_for_exit(EXIT_WAIT);
    drop(awake);
    0
}

/// No main is connected: the helper starts one, or for Exit Files ends itself, unless it
/// holds Win+E or Win+Shift+S, which Explorer then doesn't answer.
fn act_alone(item: TrayItem, options: &HelperOptions, quitter: TrayQuitter, holds_a_key: bool) {
    let mut main = Command::new(&options.files_exe);
    main.creation_flags(NO_WINDOW);
    match item {
        TrayItem::Show => drop(main.spawn()),
        TrayItem::NewWindow => drop(main.arg("--new-window").spawn()),
        TrayItem::WinE => drop(main.arg("--win-e").spawn()),
        TrayItem::Exit if holds_a_key => {}
        TrayItem::Exit => quitter.quit(),
        // Link's choices are main's; the menu offers them only while one is connected, so
        // this is one that went as the menu was open: Files starts, to pick it there.
        _ => drop(main.spawn()),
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
    fn the_settings_it_starts_with_hold_before_main_connects() {
        // Y4: `[captures] hdr_tonemap = false` holds for the first capture, not only once
        // main connects and pushes the settings again.
        let options = HelperOptions {
            role: "capture-test".into(),
            pipe: String::new(),
            files_exe: PathBuf::new(),
            hold_win_e: false,
            settings: CaptureSettings {
                hdr_tonemap: false,
                ..CaptureSettings::default()
            },
            takes_keys: false,
        };
        let pending = first_settings(&options);
        assert!(!pending.settings.hdr_tonemap);
        assert!(!files_win::hdr_tonemap(), "the process takes it at once");
        apply_to_process(&CaptureSettings::default());
        assert!(files_win::hdr_tonemap());
    }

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
        // With S in DisabledHotkeys only Files answers Win+Shift+S, whatever the PrtSc
        // keys do (A-5).
        assert_eq!(
            wanted_keys(&snip_off, true),
            [CaptureKey::Snip],
            "the snip key stays held with the capture keys off"
        );
        assert_eq!(wanted_keys(&snip_off, false), []);
    }

    fn still() -> CaptureRequest {
        CaptureRequest {
            kind: CaptureKind::Screen,
            region: None,
            delay_ms: 0,
            size: None,
        }
    }

    fn captures() -> (Captures, mpsc::Receiver<CaptureRequest>) {
        let (requests, asked) = mpsc::channel();
        let captures = Captures {
            requests: Arc::new(Mutex::new(requests)),
            busy: Arc::new(AtomicBool::new(false)),
            recording: Arc::new(Mutex::new(None)),
        };
        (captures, asked)
    }

    #[test]
    fn exit_waits_for_a_running_recording_to_be_kept() {
        // Every exit (tray Exit with no main, main's exit, sign-out) stops a running
        // recording and waits for it to be finished and kept (A-1, B-C1).
        let (captures, _asked) = captures();
        let (controls, heard) = mpsc::channel();
        captures.busy.store(true, Ordering::SeqCst);
        *lock(&captures.recording) = Some(controls);
        let recorder = {
            let captures = captures.clone();
            std::thread::spawn(move || {
                assert_eq!(heard.recv().unwrap(), Control::Stop);
                // Finishing the file takes a moment; then the capture ends.
                std::thread::sleep(Duration::from_millis(50));
                *lock(&captures.recording) = None;
                captures.busy.store(false, Ordering::SeqCst);
            })
        };
        assert!(
            captures.finish_for_exit(Duration::from_secs(5)),
            "kept before exiting"
        );
        recorder.join().unwrap();
        assert!(
            captures.finish_for_exit(Duration::from_millis(1)),
            "nothing runs: at once"
        );
        // One that never finishes: the exit goes on once the wait is over.
        let (controls, _never) = mpsc::channel();
        captures.busy.store(true, Ordering::SeqCst);
        *lock(&captures.recording) = Some(controls);
        assert!(!captures.finish_for_exit(Duration::from_millis(30)));
    }

    #[test]
    fn a_capture_asked_for_while_another_runs_is_answered() {
        // Main hears "busy" instead of nothing; a key's repeat or double press stays
        // quiet; a recording asked for while one runs stops it (A-M12).
        let (captures, asked) = captures();
        assert_eq!(captures.ask(still(), Asker::Main), Asked::Taken);
        assert_eq!(asked.try_recv().unwrap(), still());
        assert_eq!(captures.ask(still(), Asker::Main), Asked::Busy);
        assert_eq!(captures.ask(still(), Asker::Key), Asked::Dropped);
        let (controls, heard) = mpsc::channel();
        *lock(&captures.recording) = Some(controls);
        let mp4 = CaptureRequest {
            kind: CaptureKind::Mp4,
            ..still()
        };
        assert_eq!(captures.ask(mp4, Asker::Key), Asked::StoppedRecording);
        assert_eq!(heard.try_recv().unwrap(), Control::Stop);
        assert!(asked.try_recv().is_err(), "nothing else was queued");
    }

    #[test]
    fn a_capture_that_panics_clears_busy_and_tells_main() {
        // A fault on the captures thread mustn't drop every later capture, nor leave main
        // believing a recording runs (A-M12).
        let name = format!(
            r"\\.\pipe\io.github.thejaydenproject.files.test-panic-{}",
            std::process::id()
        );
        let end = HelperEnd::serve(&name, crate::link::HelperCalls::default()).unwrap();
        let (ended, hear_ended) = mpsc::channel();
        let (states, hear_state) = mpsc::channel();
        let _main = crate::link::MainEnd::connect(
            &name,
            crate::link::MainCalls {
                on_capture: Box::new(move |event| ended.send(event).unwrap()),
                on_recording: Box::new(move |state| states.send(state).unwrap()),
                ..crate::link::MainCalls::default()
            },
        )
        .unwrap();
        let (captures, asked) = captures();
        let settings = Arc::new(Mutex::new(Pending {
            settings: CaptureSettings::default(),
            is_new: false,
        }));
        let runs = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = Arc::clone(&runs);
        run_captures_with(
            asked,
            captures.clone(),
            end,
            settings,
            Arc::new(move |_, _, _, _| {
                assert!(counted.fetch_add(1, Ordering::SeqCst) > 0, "a driver fault");
                Ok(None)
            }),
        );
        assert_eq!(captures.ask(still(), Asker::Main), Asked::Taken);
        // Generous: the panic hook prints a backtrace before main is told, and where
        // RUST_BACKTRACE is set (GitHub's runners) the first one in a process loads the
        // test's symbols, which took over 5 s there. A passing run never waits this long.
        let wait = Duration::from_secs(30);
        assert_eq!(
            hear_state.recv_timeout(wait).unwrap(),
            RecordingState::default(),
            "main hears no recording runs"
        );
        assert_eq!(
            hear_ended.recv_timeout(wait).unwrap(),
            CaptureEvent::Failed("The capture stopped unexpectedly.".into())
        );
        let deadline = std::time::Instant::now() + wait;
        while captures.busy.load(Ordering::SeqCst) {
            assert!(std::time::Instant::now() < deadline, "busy never cleared");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(captures.ask(still(), Asker::Main), Asked::Taken);
        while runs.load(Ordering::SeqCst) < 2 {
            assert!(
                std::time::Instant::now() < deadline,
                "the next one never ran"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_new_taskbar_takes_the_keys_again_and_sign_out_ends_the_helper() {
        // Explorer restarted (TaskbarCreated): keys it held before may be free now (A-4).
        assert_eq!(
            reaction(TrayPick::TaskbarCreated),
            Reaction::ApplySettings { again: true }
        );
        assert_eq!(
            reaction(TrayPick::Wake),
            Reaction::ApplySettings { again: false }
        );
        // Signing out or a restart (WM_ENDSESSION): a recording is kept first (A-1).
        assert_eq!(reaction(TrayPick::EndSession), Reaction::EndSession);
        assert_eq!(
            reaction(TrayPick::Item("exit".into())),
            Reaction::Tray(TrayItem::Exit)
        );
        assert_eq!(reaction(TrayPick::Default), Reaction::Tray(TrayItem::Show));
        assert_eq!(reaction(TrayPick::WinEHeld(true)), Reaction::Held(true));
        assert_eq!(reaction(TrayPick::Hotkey(101)), Reaction::Key(101));
        assert_eq!(
            reaction(TrayPick::Item("format-c".into())),
            Reaction::Nothing
        );
        // Keep awake is the helper's own; Link's other choices are main's.
        assert_eq!(
            reaction(TrayPick::Item("keep-awake-on".into())),
            Reaction::KeepAwake(true)
        );
        assert_eq!(
            reaction(TrayPick::Item("serve-on".into())),
            Reaction::Tray(TrayItem::ServeOn)
        );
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
