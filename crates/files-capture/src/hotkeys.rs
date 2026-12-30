//! The capture keys (DESIGN Part II, "Capture hotkeys"): the six chords, and how the
//! helper takes them. RegisterHotKey first; when Windows or another program holds a
//! PrtSc chord, a low-level keyboard hook takes it instead, and only a chord neither way
//! can take is reported, with who holds it.

use crate::conflicts::Conflict;

/// RegisterHotKey's modifier bits.
pub const MOD_ALT: u32 = 0x1;
pub const MOD_CONTROL: u32 = 0x2;
pub const MOD_SHIFT: u32 = 0x4;
pub const MOD_WIN: u32 = 0x8;
/// The Print Screen key, and S.
pub const VK_SNAPSHOT: u32 = 0x2C;
pub const VK_S: u32 = 0x53;

/// A capture the keys start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CaptureKey {
    /// PrtSc: the whole screen.
    Screen,
    /// Alt+PrtSc: the front window.
    Window,
    /// Ctrl+PrtSc: a region.
    Region,
    /// Shift+PrtSc: record an MP4.
    RecordMp4,
    /// Ctrl+Shift+PrtSc: record a GIF.
    RecordGif,
    /// Win+Shift+S: a snip, in place of the Snipping Tool (needs S in DisabledHotkeys).
    Snip,
}

/// A key with its modifiers, as RegisterHotKey takes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Chord {
    pub modifiers: u32,
    pub vk: u32,
}

impl CaptureKey {
    pub const ALL: [CaptureKey; 6] = [
        CaptureKey::Screen,
        CaptureKey::Window,
        CaptureKey::Region,
        CaptureKey::RecordMp4,
        CaptureKey::RecordGif,
        CaptureKey::Snip,
    ];

    /// Its chord, as Part II gives it.
    pub fn chord(self) -> Chord {
        let (modifiers, vk) = match self {
            CaptureKey::Screen => (0, VK_SNAPSHOT),
            CaptureKey::Window => (MOD_ALT, VK_SNAPSHOT),
            CaptureKey::Region => (MOD_CONTROL, VK_SNAPSHOT),
            CaptureKey::RecordMp4 => (MOD_SHIFT, VK_SNAPSHOT),
            CaptureKey::RecordGif => (MOD_CONTROL | MOD_SHIFT, VK_SNAPSHOT),
            CaptureKey::Snip => (MOD_WIN | MOD_SHIFT, VK_S),
        };
        Chord { modifiers, vk }
    }

    /// Its name in messages and settings: `screen`, `window`, `region`, `mp4`, `gif`,
    /// `snip`.
    pub fn name(self) -> &'static str {
        match self {
            CaptureKey::Screen => "screen",
            CaptureKey::Window => "window",
            CaptureKey::Region => "region",
            CaptureKey::RecordMp4 => "mp4",
            CaptureKey::RecordGif => "gif",
            CaptureKey::Snip => "snip",
        }
    }

    pub fn named(name: &str) -> Option<CaptureKey> {
        CaptureKey::ALL.into_iter().find(|key| key.name() == name)
    }

    /// How Settings writes its chord: "Ctrl+Shift+PrtSc".
    pub fn chord_text(self) -> &'static str {
        match self {
            CaptureKey::Screen => "PrtSc",
            CaptureKey::Window => "Alt+PrtSc",
            CaptureKey::Region => "Ctrl+PrtSc",
            CaptureKey::RecordMp4 => "Shift+PrtSc",
            CaptureKey::RecordGif => "Ctrl+Shift+PrtSc",
            CaptureKey::Snip => "Win+Shift+S",
        }
    }

    /// The PrtSc chords, which the keyboard hook can take when registering fails.
    pub fn is_print_screen(self) -> bool {
        self.chord().vk == VK_SNAPSHOT
    }
}

/// Where the keys are registered: Windows itself in the helper, a fake in tests.
pub trait KeyBackend {
    /// Registers `chord` for `key`; false when Windows refuses (another holder).
    fn register(&mut self, key: CaptureKey, chord: Chord) -> bool;
    /// Lets go of every key this backend registered, and removes its hook.
    fn unregister_all(&mut self);
    /// Takes `keys` with a low-level keyboard hook; false when the hook can't be set.
    fn hook(&mut self, keys: &[(CaptureKey, Chord)]) -> bool;
}

/// What registering the keys came to: each key held, or failed with who holds it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HotkeyStatus {
    pub held: Vec<CaptureKey>,
    pub failed: Vec<(CaptureKey, Option<String>)>,
}

/// Takes `keys` through `backend`, in place of whatever it held before: no keys lets
/// go of everything (`captures.keys` off). `conflicts` name the holders of a key that
/// can't be taken; File Explorer is named for Win+Shift+S only while
/// `explorer_may_hold_snip`.
pub fn register(
    backend: &mut dyn KeyBackend,
    keys: &[CaptureKey],
    conflicts: &[Conflict],
    explorer_may_hold_snip: bool,
) -> HotkeyStatus {
    backend.unregister_all();
    let mut registered = Vec::new();
    let mut to_hook = Vec::new();
    for &key in keys {
        if backend.register(key, key.chord()) {
            registered.push(key);
        } else if key.is_print_screen() {
            to_hook.push((key, key.chord()));
        }
    }
    let hooked = !to_hook.is_empty() && backend.hook(&to_hook);
    let is_held = |key: &CaptureKey| {
        registered.contains(key) || (hooked && to_hook.iter().any(|(k, _)| k == key))
    };
    HotkeyStatus {
        held: keys.iter().copied().filter(|key| is_held(key)).collect(),
        failed: keys
            .iter()
            .copied()
            .filter(|key| !is_held(key))
            .map(|key| (key, holder_of(key, conflicts, explorer_may_hold_snip)))
            .collect(),
    }
}

/// Who holds `key`, as far as Files can tell: File Explorer holds Win+Shift+S while it
/// may (`explorer_may_hold_snip`); otherwise, and for a PrtSc chord, the first conflict
/// that can hold it.
fn holder_of(
    key: CaptureKey,
    conflicts: &[Conflict],
    explorer_may_hold_snip: bool,
) -> Option<String> {
    if key == CaptureKey::Snip && explorer_may_hold_snip {
        return Some("File Explorer".to_owned());
    }
    conflicts
        .iter()
        .find(|conflict| conflict.may_hold(key))
        .map(Conflict::holder)
}

/// Whether File Explorer may still hold Win+Shift+S: S isn't in DisabledHotkeys (the key
/// is Explorer's own), or the running Explorer started before S was written there (it
/// reads the list only as it starts). Times Files can't read blame no one: after a
/// restart, a refusal is some other program's.
pub fn explorer_may_hold_snip(
    s_taken: bool,
    explorer_started: Option<u64>,
    s_written: Option<u64>,
) -> bool {
    if !s_taken {
        return true;
    }
    matches!((explorer_started, s_written), (Some(started), Some(written)) if started < written)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn win_shift_s_is_blamed_on_explorer_only_while_it_may_hold_it() {
        // Explorer keeps Win+Shift+S until it restarts with S in DisabledHotkeys; after
        // that a refusal is someone else's, named when Files can tell (B-9).
        assert_eq!(
            holder_of(CaptureKey::Snip, &[], true),
            Some("File Explorer".into())
        );
        assert_eq!(holder_of(CaptureKey::Snip, &[], false), None);
        assert_eq!(
            holder_of(
                CaptureKey::Snip,
                &[Conflict::OtherHolder("Greenshot".into())],
                false
            ),
            Some("Greenshot".into())
        );
        // When Explorer may hold it: S not taken (its own key), or Explorer started
        // before S was written to DisabledHotkeys; unknown blames no one.
        assert!(explorer_may_hold_snip(false, Some(10), Some(5)));
        assert!(explorer_may_hold_snip(true, Some(5), Some(10)));
        assert!(
            !explorer_may_hold_snip(true, Some(10), Some(5)),
            "restarted since"
        );
        assert!(!explorer_may_hold_snip(true, None, Some(5)));
    }

    /// Windows as a test sees it: chords another program holds fail, and the hook takes
    /// what it's given unless told it can't.
    #[derive(Default)]
    struct FakeBackend {
        taken_by_others: Vec<Chord>,
        hook_fails: bool,
        registered: Vec<CaptureKey>,
        hooked: Vec<CaptureKey>,
        released: usize,
    }

    impl KeyBackend for FakeBackend {
        fn register(&mut self, key: CaptureKey, chord: Chord) -> bool {
            if self.taken_by_others.contains(&chord) {
                return false;
            }
            self.registered.push(key);
            true
        }

        fn unregister_all(&mut self) {
            self.registered.clear();
            self.hooked.clear();
            self.released += 1;
        }

        fn hook(&mut self, keys: &[(CaptureKey, Chord)]) -> bool {
            if self.hook_fails {
                return false;
            }
            self.hooked.extend(keys.iter().map(|(key, _)| *key));
            true
        }
    }

    fn five() -> Vec<CaptureKey> {
        CaptureKey::ALL[..5].to_vec()
    }

    #[test]
    fn the_chords_are_part_twos() {
        let chord = |modifiers, vk| Chord { modifiers, vk };
        assert_eq!(CaptureKey::Screen.chord(), chord(0, VK_SNAPSHOT));
        assert_eq!(CaptureKey::Window.chord(), chord(MOD_ALT, VK_SNAPSHOT));
        assert_eq!(CaptureKey::Region.chord(), chord(MOD_CONTROL, VK_SNAPSHOT));
        assert_eq!(CaptureKey::RecordMp4.chord(), chord(MOD_SHIFT, VK_SNAPSHOT));
        assert_eq!(
            CaptureKey::RecordGif.chord(),
            chord(MOD_CONTROL | MOD_SHIFT, VK_SNAPSHOT)
        );
        assert_eq!(CaptureKey::Snip.chord(), chord(MOD_WIN | MOD_SHIFT, VK_S));
        let texts: Vec<&str> = CaptureKey::ALL.iter().map(|k| k.chord_text()).collect();
        assert_eq!(
            texts,
            [
                "PrtSc",
                "Alt+PrtSc",
                "Ctrl+PrtSc",
                "Shift+PrtSc",
                "Ctrl+Shift+PrtSc",
                "Win+Shift+S"
            ]
        );
        for key in CaptureKey::ALL {
            assert_eq!(CaptureKey::named(key.name()), Some(key));
        }
        assert!(!CaptureKey::Snip.is_print_screen());
    }

    #[test]
    fn every_key_registers_when_nothing_holds_them() {
        let mut windows = FakeBackend::default();
        let status = register(&mut windows, &five(), &[], true);
        assert_eq!(status.held, five());
        assert!(status.failed.is_empty());
        assert_eq!(windows.registered, five());
        assert!(windows.hooked.is_empty(), "no hook when nothing is held");
    }

    #[test]
    fn failed_registration_falls_back_to_hook() {
        // Windows' own setting (or ShareX) holds PrtSc: RegisterHotKey refuses it.
        let mut windows = FakeBackend {
            taken_by_others: vec![CaptureKey::Screen.chord()],
            ..FakeBackend::default()
        };
        let status = register(
            &mut windows,
            &five(),
            &[Conflict::SnippingToolPrintScreen],
            true,
        );
        assert_eq!(windows.hooked, [CaptureKey::Screen], "the hook takes PrtSc");
        assert_eq!(status.held, five(), "held either way");
        assert!(status.failed.is_empty());
    }

    #[test]
    fn a_key_neither_way_can_take_names_its_holder() {
        let mut windows = FakeBackend {
            taken_by_others: vec![CaptureKey::Screen.chord(), CaptureKey::Snip.chord()],
            hook_fails: true,
            ..FakeBackend::default()
        };
        let keys = CaptureKey::ALL.to_vec();
        let status = register(&mut windows, &keys, &[Conflict::ShareXRunning], true);
        assert_eq!(
            status.held,
            [
                CaptureKey::Window,
                CaptureKey::Region,
                CaptureKey::RecordMp4,
                CaptureKey::RecordGif
            ]
        );
        assert_eq!(
            status.failed,
            [
                (CaptureKey::Screen, Some("ShareX".to_owned())),
                // Explorer holds Win+Shift+S until S is in DisabledHotkeys and it restarts.
                (CaptureKey::Snip, Some("File Explorer".to_owned())),
            ]
        );
    }

    #[test]
    fn keys_off_unregisters_everything() {
        let mut windows = FakeBackend::default();
        register(&mut windows, &five(), &[], true);
        let status = register(&mut windows, &[], &[], true);
        assert_eq!(status, HotkeyStatus::default());
        assert!(windows.registered.is_empty() && windows.hooked.is_empty());
        assert_eq!(windows.released, 2, "each call starts from nothing held");
    }
}
