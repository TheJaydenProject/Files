//! Who may hold the capture keys (DESIGN Part II, Gotcha 2): Windows' own Print screen
//! setting, ShareX, or another program, each named with how to fix it.

use crate::hotkeys::CaptureKey;

/// Where Windows keeps "Use the Print screen key to open screen capture".
const KEYBOARD: &str = r"Control Panel\Keyboard";
const SNIPPING: &str = "PrintScreenKeyForSnippingEnabled";
/// Capture tools that take PrtSc chords for themselves while they run: each program's
/// file name, and the name people know it by (ShareX is a conflict of its own).
const CAPTURE_TOOLS: [(&str, &str); 9] = [
    ("Greenshot.exe", "Greenshot"),
    ("Lightshot.exe", "Lightshot"),
    ("Snagit32.exe", "Snagit"),
    ("SnagitCapture.exe", "Snagit"),
    ("PicPick.exe", "PicPick"),
    ("flameshot.exe", "Flameshot"),
    ("Monosnap.exe", "Monosnap"),
    ("Screenpresso.exe", "Screenpresso"),
    ("Gyazo.exe", "Gyazo"),
];

/// Something that holds, or may hold, a capture key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Conflict {
    /// Windows' "Use the Print screen key to open screen capture" holds PrtSc.
    SnippingToolPrintScreen,
    /// ShareX is running and may hold the PrtSc keys.
    ShareXRunning,
    /// Another capture tool is running and may hold a key.
    OtherHolder(String),
}

impl Conflict {
    /// Who holds the key, as a failed key names it.
    pub fn holder(&self) -> String {
        match self {
            Conflict::SnippingToolPrintScreen => "Windows' Print screen setting".to_owned(),
            Conflict::ShareXRunning => "ShareX".to_owned(),
            Conflict::OtherHolder(name) => name.clone(),
        }
    }

    /// The sentence Settings shows, with the fix.
    pub fn fix(&self) -> String {
        match self {
            Conflict::SnippingToolPrintScreen => "Windows' “Use the Print screen key to open screen capture” setting holds PrtSc. Turn it off in Windows Settings, Accessibility, Keyboard.".to_owned(),
            Conflict::ShareXRunning => {
                "ShareX is running and may hold the PrtSc keys. Turn off its hotkeys, or quit it."
                    .to_owned()
            }
            Conflict::OtherHolder(name) => {
                format!("{name} is running and may hold the key. Turn off its hotkeys, or quit it.")
            }
        }
    }

    /// Its name in messages: `snipping-tool`, `sharex`, `other`.
    pub fn kind(&self) -> &'static str {
        match self {
            Conflict::SnippingToolPrintScreen => "snipping-tool",
            Conflict::ShareXRunning => "sharex",
            Conflict::OtherHolder(_) => "other",
        }
    }

    /// Whether it can be what holds `key`: Windows' setting holds plain PrtSc only, and
    /// ShareX any PrtSc chord.
    pub fn may_hold(&self, key: CaptureKey) -> bool {
        match self {
            Conflict::SnippingToolPrintScreen => key == CaptureKey::Screen,
            Conflict::ShareXRunning => key.is_print_screen(),
            Conflict::OtherHolder(_) => true,
        }
    }
}

/// The conflicts on this PC: the Print screen setting under `registry_prefix` (empty:
/// HKCU itself; a sandbox key in tests), and ShareX among `processes` (exe names).
pub fn conflicts_in(registry_prefix: &str, processes: &[String]) -> Vec<Conflict> {
    let mut found = Vec::new();
    let setting = files_win::hkcu_get(&format!("{registry_prefix}{KEYBOARD}"), SNIPPING)
        .ok()
        .flatten();
    // A DWORD of 1 is on; no value is Windows' own default, left unnamed here: when it
    // holds PrtSc, registering fails and the keyboard hook takes the key anyway.
    let is_on = setting.and_then(|value| {
        value
            .data
            .get(..4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }) == Some(1);
    if is_on {
        found.push(Conflict::SnippingToolPrintScreen);
    }
    if processes
        .iter()
        .any(|name| name.eq_ignore_ascii_case("ShareX.exe"))
    {
        found.push(Conflict::ShareXRunning);
    }
    // Other capture tools running, each named once, in the order they were found.
    for process in processes {
        let tool = CAPTURE_TOOLS
            .iter()
            .find(|(exe, _)| process.eq_ignore_ascii_case(exe))
            .map(|(_, name)| Conflict::OtherHolder((*name).to_owned()));
        if let Some(tool) = tool
            && !found.contains(&tool)
        {
            found.push(tool);
        }
    }
    found
}

/// The conflicts on this PC now.
pub fn conflicts() -> Vec<Conflict> {
    let processes = files_win::process_names().unwrap_or_default();
    conflicts_in("", &processes)
}

#[cfg(test)]
mod tests {
    use files_win::RegValue;

    use super::*;

    /// A sandbox key of the test's own under Files' vendor key, removed however the test
    /// ends: the real Print screen setting is never read or written.
    struct Sandbox(String);

    impl Sandbox {
        fn new(test: &str) -> Sandbox {
            Sandbox(format!(
                r"Software\TheJaydenProject\Files\Test\capture-{test}-{}\",
                std::process::id()
            ))
        }

        fn set_snipping(&self, on: u32) {
            let value = RegValue {
                kind: 4,
                data: on.to_le_bytes().to_vec(),
            };
            files_win::hkcu_set(&format!("{}{KEYBOARD}", self.0), SNIPPING, &value).unwrap();
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = files_win::hkcu_delete_tree(self.0.trim_end_matches('\\'));
            for parent in [
                r"Software\TheJaydenProject\Files\Test",
                r"Software\TheJaydenProject\Files",
                r"Software\TheJaydenProject",
            ] {
                let _ = files_win::hkcu_delete_key_if_empty(parent);
            }
        }
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn conflicts_are_named() {
        let sandbox = Sandbox::new("named");
        sandbox.set_snipping(1);
        let found = conflicts_in(&sandbox.0, &names(&["explorer.exe", "ShareX.exe"]));
        assert_eq!(
            found,
            [Conflict::SnippingToolPrintScreen, Conflict::ShareXRunning]
        );
        assert_eq!(
            found[0].fix(),
            "Windows' “Use the Print screen key to open screen capture” setting holds PrtSc. Turn it off in Windows Settings, Accessibility, Keyboard."
        );
        assert_eq!(
            found[1].fix(),
            "ShareX is running and may hold the PrtSc keys. Turn off its hotkeys, or quit it."
        );
        assert_eq!(found[0].holder(), "Windows' Print screen setting");
        assert_eq!(found[1].holder(), "ShareX");
        assert_eq!(
            Conflict::OtherHolder("Greenshot".into()).fix(),
            "Greenshot is running and may hold the key. Turn off its hotkeys, or quit it."
        );
        let kinds: Vec<&str> = found.iter().map(Conflict::kind).collect();
        assert_eq!(kinds, ["snipping-tool", "sharex"]);
    }

    #[test]
    fn a_pc_without_either_has_no_conflicts() {
        let sandbox = Sandbox::new("clean");
        sandbox.set_snipping(0);
        assert!(conflicts_in(&sandbox.0, &names(&["explorer.exe", "files.exe"])).is_empty());
        // No value at all: Windows' setting was never touched.
        let empty = Sandbox::new("unset");
        assert!(conflicts_in(&empty.0, &[]).is_empty());
        // Process names compare without case, as Windows names them.
        assert_eq!(
            conflicts_in(&empty.0, &names(&["SHAREX.EXE"])),
            [Conflict::ShareXRunning]
        );
    }

    #[test]
    fn capture_tools_that_are_running_are_named() {
        // A key no one could be named for read "held by another program" with no fix
        // (B-9): a known capture tool that is running is named, with how to fix it.
        let empty = Sandbox::new("tools");
        assert_eq!(
            conflicts_in(&empty.0, &names(&["Greenshot.exe", "explorer.exe"])),
            [Conflict::OtherHolder("Greenshot".into())]
        );
        assert_eq!(
            conflicts_in(&empty.0, &names(&["SNAGIT32.EXE", "Lightshot.exe"])),
            [
                Conflict::OtherHolder("Snagit".into()),
                Conflict::OtherHolder("Lightshot".into())
            ]
        );
        assert!(conflicts_in(&empty.0, &names(&["notepad.exe"])).is_empty());
    }

    #[test]
    fn each_conflict_holds_only_what_it_can() {
        let snipping = Conflict::SnippingToolPrintScreen;
        assert!(snipping.may_hold(CaptureKey::Screen));
        assert!(!snipping.may_hold(CaptureKey::Region), "only plain PrtSc");
        assert!(!snipping.may_hold(CaptureKey::Snip));
        let sharex = Conflict::ShareXRunning;
        assert!(sharex.may_hold(CaptureKey::RecordGif));
        assert!(!sharex.may_hold(CaptureKey::Snip));
        assert!(Conflict::OtherHolder("x".into()).may_hold(CaptureKey::Snip));
    }
}
