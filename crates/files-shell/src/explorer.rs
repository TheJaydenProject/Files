//! Explorer takeover (DESIGN §7.11, FR-1, B-4): Win+E and folder opening point at the
//! handoff stub. The values they replace are recorded first and put back exactly, keys
//! Files made are removed again, and a value another app owns is never overwritten.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use files_win::RegValue;

use crate::registry::RegRoot;

/// Win+E's command (§7.11).
pub const WIN_E: &str =
    r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow\command";
/// Opening a folder, a directory and a drive.
pub const FOLDER_VERBS: [&str; 3] = [
    r"Software\Classes\Folder\shell\open\command",
    r"Software\Classes\Directory\shell\open\command",
    r"Software\Classes\Drive\shell\open\command",
];
/// Where `DisabledHotkeys` lives: an `E` there stops Explorer taking Win+E.
pub const ADVANCED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
pub const HOTKEYS: &str = "DisabledHotkeys";
/// The undo record (§7.11): the exact previous values, the stub and `files.exe`.
pub const RECORD: &str = r"Software\TheJaydenProject\Files\WinE";
/// The snip key's own undo record (`captures.snip`): whether Files added the S, and
/// whether DisabledHotkeys existed before.
pub const SNIP_RECORD: &str = r"Software\TheJaydenProject\Files\Snip";

/// What to take over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TakeoverOptions {
    pub folders: bool,
    pub win_e: bool,
    /// The tray holds Win+E itself: instant, with no new process (needs Explorer to
    /// restart before it takes effect).
    pub tray_holds_win_e: bool,
}

/// What Files holds now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TakeoverStatus {
    pub folders: bool,
    pub win_e: bool,
    pub tray_holds_win_e: bool,
}

impl TakeoverStatus {
    pub fn is_on(&self) -> bool {
        self.folders || self.win_e || self.tray_holds_win_e
    }
}

/// What restoring put back.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RestoreReport {
    /// Values written back or removed.
    pub values: usize,
    /// Keys Files had made, removed again.
    pub keys: usize,
    /// The stub the record named, to delete.
    pub stub: Option<PathBuf>,
}

/// Why takeover changed nothing.
#[derive(Debug)]
pub enum TakeoverError {
    /// Another app owns `value` at `key`: Settings names it, and nothing is written.
    OwnedByOther {
        key: String,
        value: String,
    },
    Registry(io::Error),
}

impl fmt::Display for TakeoverError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TakeoverError::OwnedByOther { key, value } => write!(
                f,
                "Another app holds this: {value} (HKEY_CURRENT_USER\\{key}). Turn its takeover off first; Files changed nothing."
            ),
            TakeoverError::Registry(e) => write!(f, "Windows refused the registry change: {e}"),
        }
    }
}

impl std::error::Error for TakeoverError {}

impl From<io::Error> for TakeoverError {
    fn from(e: io::Error) -> Self {
        TakeoverError::Registry(e)
    }
}

/// Explorer takeover over `root`: the real HKCU, or a test's sandbox.
pub struct Takeover {
    root: RegRoot,
}

impl Takeover {
    pub fn new(root: RegRoot) -> Takeover {
        Takeover { root }
    }

    /// Points what `options` names at `stub`, recording what was there first. Refuses,
    /// writing nothing, when another app owns a value.
    pub fn enable(
        &self,
        options: TakeoverOptions,
        stub: &Path,
        files_exe: &Path,
    ) -> Result<(), TakeoverError> {
        // Changing what's held starts again from the values recorded before.
        if files_win::hkcu_key_exists(&self.root.path(RECORD)) {
            self.restore()?;
        }
        let targets = targets(options, stub);
        // Every value is checked before any is written.
        let mut before = Vec::with_capacity(targets.len());
        for target in &targets {
            let path = self.root.path(target.key);
            let now = files_win::hkcu_get(&path, target.name)?;
            if let Some(value) = &now
                && !is_free(target.name, value)
            {
                return Err(TakeoverError::OwnedByOther {
                    key: path,
                    value: value.as_text().unwrap_or_default(),
                });
            }
            // A key whose command names the stub holds a takeover's leftovers (its record
            // lost): recorded as nothing, so a restore never puts the stub back.
            let leftover = files_win::hkcu_get(&path, "")?.is_some_and(|v| names_stub(&v));
            before.push(now.filter(|_| !leftover));
        }
        let hotkeys = files_win::hkcu_get(&self.root.path(ADVANCED), HOTKEYS)?;
        let hotkeys_now = hotkeys
            .as_ref()
            .and_then(RegValue::as_text)
            .unwrap_or_default();
        let adds_e = options.tray_holds_win_e && !hotkeys_now.to_ascii_uppercase().contains('E');
        let mut keys: Vec<&str> = targets.iter().map(|t| t.key).collect();
        if adds_e {
            keys.push(ADVANCED);
        }
        let created = self.missing_keys(&keys);
        // The record first: whatever happens after, restore can put things back.
        let record = Record {
            stub,
            files_exe,
            targets: &targets,
            before: &before,
            created: &created,
            tray: options.tray_holds_win_e,
            hotkeys_added: if adds_e { "E" } else { "" },
        };
        self.write_record(&record)?;
        let written = (|| -> io::Result<()> {
            for target in &targets {
                files_win::hkcu_set(
                    &self.root.path(target.key),
                    target.name,
                    &RegValue::string(&target.value),
                )?;
            }
            if adds_e {
                let letters = format!("{hotkeys_now}E");
                files_win::hkcu_set(
                    &self.root.path(ADVANCED),
                    HOTKEYS,
                    &RegValue::string(&letters),
                )?;
            }
            Ok(())
        })();
        if let Err(e) = written {
            let _ = self.restore();
            return Err(e.into());
        }
        Ok(())
    }

    /// Puts back what the record says, removes the keys Files made and the hotkey letters
    /// it added, and forgets the record. A value another app has taken since stays theirs.
    /// With no record, it removes whatever still points at the stub.
    pub fn restore(&self) -> Result<RestoreReport, TakeoverError> {
        let record = self.root.path(RECORD);
        if !files_win::hkcu_key_exists(&record) {
            return self.repair();
        }
        let text = |name: &str| -> io::Result<Option<String>> {
            Ok(files_win::hkcu_get(&record, name)?.and_then(|v| v.as_text()))
        };
        let number = |name: &str| -> io::Result<u32> {
            Ok(files_win::hkcu_get(&record, name)?.map_or(0, |v| dword_of(&v)))
        };
        let mut report = RestoreReport {
            stub: text("stub")?.map(PathBuf::from),
            ..RestoreReport::default()
        };
        for i in 0..number("count")? {
            let (Some(key), Some(name)) =
                (text(&format!("v{i}.key"))?, text(&format!("v{i}.name"))?)
            else {
                continue;
            };
            let path = self.root.path(&key);
            if !still_files(&name, files_win::hkcu_get(&path, &name)?.as_ref()) {
                continue;
            }
            if number(&format!("v{i}.had"))? == 1 {
                let data = files_win::hkcu_get(&record, &format!("v{i}.data"))?
                    .map(|v| v.data)
                    .unwrap_or_default();
                let kind = number(&format!("v{i}.kind"))?;
                files_win::hkcu_set(&path, &name, &RegValue { kind, data })?;
            } else {
                files_win::hkcu_delete_value(&path, &name)?;
            }
            report.values += 1;
        }
        let added = text("hotkeys_added")?.unwrap_or_default();
        if !added.is_empty() {
            let advanced = self.root.path(ADVANCED);
            let now = files_win::hkcu_get(&advanced, HOTKEYS)?
                .and_then(|v| v.as_text())
                .unwrap_or_default();
            let kept = without_letters(&now, &added);
            // An empty value goes: none is left where none was, whichever of Win+E and
            // the snip key went back first (A-M13).
            if kept.is_empty() {
                files_win::hkcu_delete_value(&advanced, HOTKEYS)?;
            } else {
                files_win::hkcu_set(&advanced, HOTKEYS, &RegValue::string(&kept))?;
            }
            report.values += 1;
        }
        // Keys Files made go again, deepest first, while nothing else is in them: an empty
        // one would hide Windows' own default.
        for j in 0..number("created")? {
            if let Some(key) = text(&format!("c{j}"))? {
                let path = self.root.path(&key);
                files_win::hkcu_delete_key_if_empty(&path)?;
                if !files_win::hkcu_key_exists(&path) {
                    report.keys += 1;
                }
            }
        }
        files_win::hkcu_delete_tree(&record)?;
        for vendor in [
            r"Software\TheJaydenProject\Files",
            r"Software\TheJaydenProject",
        ] {
            files_win::hkcu_delete_key_if_empty(&self.root.path(vendor))?;
        }
        Ok(report)
    }

    /// Restore without a record: commands that name the stub go, with the empty
    /// DelegateExecute Files writes beside them, then their keys while empty (an empty
    /// one would hide Windows' own default). DisabledHotkeys is left: whose letters are
    /// there can't be told.
    fn repair(&self) -> Result<RestoreReport, TakeoverError> {
        let mut report = RestoreReport::default();
        for key in std::iter::once(WIN_E).chain(FOLDER_VERBS) {
            let path = self.root.path(key);
            if !files_win::hkcu_get(&path, "")?.is_some_and(|v| names_stub(&v)) {
                continue;
            }
            files_win::hkcu_delete_value(&path, "")?;
            let delegate = files_win::hkcu_get(&path, "DelegateExecute")?;
            if delegate
                .and_then(|v| v.as_text())
                .is_some_and(|t| t.is_empty())
            {
                files_win::hkcu_delete_value(&path, "DelegateExecute")?;
            }
            report.values += 1;
            let mut emptied = key;
            while !matches!(emptied, r"Software\Classes" | r"Software\Classes\CLSID") {
                files_win::hkcu_delete_key_if_empty(&self.root.path(emptied))?;
                match emptied.rsplit_once('\\') {
                    Some((parent, _)) => emptied = parent,
                    None => break,
                }
            }
        }
        Ok(report)
    }

    /// `captures.snip` on (FR-16): S joins DisabledHotkeys, once, so Explorer lets go of
    /// Win+Shift+S when it restarts (and of Win+S, Windows search, with it). Recorded, so
    /// turning it off takes out only the S Files added.
    pub fn take_snip_key(&self) -> Result<(), TakeoverError> {
        let record = self.root.path(SNIP_RECORD);
        let advanced = self.root.path(ADVANCED);
        let now = files_win::hkcu_get(&advanced, HOTKEYS)?;
        let letters = now.as_ref().and_then(RegValue::as_text).unwrap_or_default();
        let has_s = letters.to_ascii_uppercase().contains('S');
        if files_win::hkcu_key_exists(&record) {
            // Taken before: only an S Files added and someone took out goes back.
            let added = files_win::hkcu_get(&record, "added")?
                .and_then(|v| v.as_text())
                .unwrap_or_default();
            if !added.is_empty() && !has_s {
                files_win::hkcu_set(
                    &advanced,
                    HOTKEYS,
                    &RegValue::string(&format!("{letters}S")),
                )?;
            }
            return Ok(());
        }
        // The record first: whatever happens after, give_back_snip_key can undo it.
        files_win::hkcu_set(
            &record,
            "added",
            &RegValue::string(if has_s { "" } else { "S" }),
        )?;
        if !has_s {
            files_win::hkcu_set(
                &advanced,
                HOTKEYS,
                &RegValue::string(&format!("{letters}S")),
            )?;
        }
        Ok(())
    }

    /// `captures.snip` off: takes out the S Files added; an S that was there before stays.
    pub fn give_back_snip_key(&self) -> Result<(), TakeoverError> {
        let record = self.root.path(SNIP_RECORD);
        if !files_win::hkcu_key_exists(&record) {
            return Ok(());
        }
        let added = files_win::hkcu_get(&record, "added")?
            .and_then(|v| v.as_text())
            .unwrap_or_default();
        if !added.is_empty() {
            let advanced = self.root.path(ADVANCED);
            let now = files_win::hkcu_get(&advanced, HOTKEYS)?
                .and_then(|v| v.as_text())
                .unwrap_or_default();
            let kept = without_letters(&now, &added);
            // An empty value goes, as restore's does (A-M13).
            if kept.is_empty() {
                files_win::hkcu_delete_value(&advanced, HOTKEYS)?;
            } else {
                files_win::hkcu_set(&advanced, HOTKEYS, &RegValue::string(&kept))?;
            }
        }
        files_win::hkcu_delete_tree(&record)?;
        for vendor in [
            r"Software\TheJaydenProject\Files",
            r"Software\TheJaydenProject",
        ] {
            files_win::hkcu_delete_key_if_empty(&self.root.path(vendor))?;
        }
        Ok(())
    }

    /// Whether Files keeps a record of taking the snip key, whatever DisabledHotkeys holds.
    pub fn snip_key_recorded(&self) -> bool {
        files_win::hkcu_key_exists(&self.root.path(SNIP_RECORD))
    }

    /// Whether Files has S in DisabledHotkeys now.
    pub fn snip_key_taken(&self) -> bool {
        files_win::hkcu_key_exists(&self.root.path(SNIP_RECORD))
            && files_win::hkcu_get(&self.root.path(ADVANCED), HOTKEYS)
                .ok()
                .flatten()
                .and_then(|v| v.as_text())
                .is_some_and(|letters| letters.to_ascii_uppercase().contains('S'))
    }

    /// What Files holds now, read from the values themselves.
    pub fn status(&self) -> TakeoverStatus {
        let points_at_stub = |key: &str| {
            files_win::hkcu_get(&self.root.path(key), "")
                .ok()
                .flatten()
                .and_then(|v| v.as_text())
                .is_some_and(|text| text.to_ascii_lowercase().contains("files-open.exe"))
        };
        let tray_asked = files_win::hkcu_get(&self.root.path(RECORD), "tray")
            .ok()
            .flatten()
            .is_some_and(|v| dword_of(&v) == 1);
        let e_disabled = files_win::hkcu_get(&self.root.path(ADVANCED), HOTKEYS)
            .ok()
            .flatten()
            .and_then(|v| v.as_text())
            .is_some_and(|letters| letters.to_ascii_uppercase().contains('E'));
        TakeoverStatus {
            folders: FOLDER_VERBS.iter().all(|verb| points_at_stub(verb)),
            win_e: points_at_stub(WIN_E),
            tray_holds_win_e: tray_asked && e_disabled,
        }
    }

    /// The keys among `keys` (and their parents) that aren't there yet, deepest first.
    fn missing_keys(&self, keys: &[&str]) -> Vec<String> {
        let mut missing: Vec<String> = Vec::new();
        for key in keys {
            let parts: Vec<&str> = key.split('\\').collect();
            for depth in (1..=parts.len()).rev() {
                let partial = parts[..depth].join("\\");
                if files_win::hkcu_key_exists(&self.root.path(&partial)) {
                    break;
                }
                if !missing.contains(&partial) {
                    missing.push(partial);
                }
            }
        }
        // Deepest first, so each is empty by the time it's removed.
        missing.sort_by_key(|key| std::cmp::Reverse(key.matches('\\').count()));
        missing
    }

    fn write_record(&self, record: &Record<'_>) -> io::Result<()> {
        let path = self.root.path(RECORD);
        let set = |name: &str, value: RegValue| files_win::hkcu_set(&path, name, &value);
        set("stub", RegValue::string(&record.stub.to_string_lossy()))?;
        set(
            "files",
            RegValue::string(&record.files_exe.to_string_lossy()),
        )?;
        set("tray", dword(u32::from(record.tray)))?;
        set("hotkeys_added", RegValue::string(record.hotkeys_added))?;
        for (i, (target, before)) in record.targets.iter().zip(record.before).enumerate() {
            set(&format!("v{i}.key"), RegValue::string(target.key))?;
            set(&format!("v{i}.name"), RegValue::string(target.name))?;
            set(&format!("v{i}.had"), dword(u32::from(before.is_some())))?;
            if let Some(before) = before {
                set(&format!("v{i}.kind"), dword(before.kind))?;
                set(
                    &format!("v{i}.data"),
                    RegValue {
                        kind: REG_BINARY,
                        data: before.data.clone(),
                    },
                )?;
            }
        }
        set("count", dword(count(record.targets.len())))?;
        for (j, key) in record.created.iter().enumerate() {
            set(&format!("c{j}"), RegValue::string(key))?;
        }
        set("created", dword(count(record.created.len())))
    }
}

/// One value takeover writes: where, and what it becomes.
struct Target {
    key: &'static str,
    name: &'static str,
    value: String,
}

/// What the undo record keeps (§7.11), as flat values the stub reads with plain calls.
struct Record<'a> {
    stub: &'a Path,
    files_exe: &'a Path,
    targets: &'a [Target],
    before: &'a [Option<RegValue>],
    created: &'a [String],
    tray: bool,
    hotkeys_added: &'a str,
}

const REG_BINARY: u32 = 3;
const REG_DWORD: u32 = 4;
/// Explorer's own handler for opening folders and Win+E, as Windows' defaults name it.
const EXPLORER_HANDLER: &str = "{11dbb47c-a525-400b-9e80-a54615a090c0}";

fn targets(options: TakeoverOptions, stub: &Path) -> Vec<Target> {
    let stub = stub.display();
    let mut targets = Vec::new();
    let mut point = |key: &'static str, command: String| {
        targets.push(Target {
            key,
            name: "",
            value: command,
        });
        targets.push(Target {
            key,
            name: "DelegateExecute",
            value: String::new(),
        });
    };
    if options.win_e {
        point(WIN_E, format!("\"{stub}\" --wine"));
    }
    if options.folders {
        for verb in FOLDER_VERBS {
            point(verb, format!("\"{stub}\" \"%1\""));
        }
    }
    targets
}

/// A command that runs the stub.
fn names_stub(value: &RegValue) -> bool {
    value
        .as_text()
        .is_some_and(|text| text.to_ascii_lowercase().contains("files-open.exe"))
}

/// Whether the value Files wrote as `name` is still Files' own, so a restore may change it:
/// its command, or its empty DelegateExecute. Gone is fine too.
fn still_files(name: &str, now: Option<&RegValue>) -> bool {
    let Some(value) = now else {
        return true;
    };
    if name.is_empty() {
        names_stub(value)
    } else if name.eq_ignore_ascii_case("DelegateExecute") {
        value.as_text().is_some_and(|text| text.is_empty())
    } else {
        true
    }
}

/// A value Files may replace: nothing at all, Explorer's own, or Files' own.
fn is_free(name: &str, value: &RegValue) -> bool {
    let Some(text) = value.as_text() else {
        return false;
    };
    let lower = text.trim().to_ascii_lowercase();
    let exe = lower
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim_matches('"');
    lower.is_empty()
        || lower.contains("files-open.exe")
        || (name.is_empty()
            && (exe == r"%systemroot%\explorer.exe"
                || exe == "explorer.exe"
                || exe.ends_with(r"\explorer.exe")))
        || (name.eq_ignore_ascii_case("DelegateExecute") && lower == EXPLORER_HANDLER)
}

/// `letters` without one of each letter in `remove`.
fn without_letters(letters: &str, remove: &str) -> String {
    let mut kept: Vec<char> = letters.chars().collect();
    for letter in remove.chars() {
        if let Some(at) = kept.iter().position(|c| c.eq_ignore_ascii_case(&letter)) {
            kept.remove(at);
        }
    }
    kept.into_iter().collect()
}

fn dword(n: u32) -> RegValue {
    RegValue {
        kind: REG_DWORD,
        data: n.to_le_bytes().to_vec(),
    }
}

fn dword_of(value: &RegValue) -> u32 {
    value
        .data
        .get(..4)
        .and_then(|bytes| bytes.try_into().ok())
        .map_or(0, u32::from_le_bytes)
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STUB: &str = r"C:\Users\me\AppData\Local\io.github.thejaydenproject.files\files-open.exe";
    const FILES: &str = r"C:\Users\me\AppData\Local\Files\files.exe";

    /// A sandbox of the test's own, removed however the test ends.
    struct Sandbox(RegRoot);

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = self.0.remove_sandbox();
        }
    }

    fn sandbox(test: &str) -> (Sandbox, Takeover) {
        let root = RegRoot::sandbox(&format!("takeover-{test}-{}", std::process::id()));
        (Sandbox(root.clone()), Takeover::new(root))
    }

    fn text(root: &RegRoot, key: &str, name: &str) -> Option<String> {
        files_win::hkcu_get(&root.path(key), name)
            .unwrap()
            .and_then(|v| v.as_text())
    }

    fn all() -> TakeoverOptions {
        TakeoverOptions {
            folders: true,
            win_e: true,
            tray_holds_win_e: true,
        }
    }

    #[test]
    fn enable_writes_design_values_and_records_previous() {
        let (sandbox, takeover) = sandbox("enable");
        let root = &sandbox.0;
        takeover
            .enable(all(), Path::new(STUB), Path::new(FILES))
            .unwrap();
        assert_eq!(
            text(root, WIN_E, "").as_deref(),
            Some(format!("\"{STUB}\" --wine").as_str())
        );
        assert_eq!(text(root, WIN_E, "DelegateExecute").as_deref(), Some(""));
        for verb in FOLDER_VERBS {
            assert_eq!(
                text(root, verb, "").as_deref(),
                Some(format!("\"{STUB}\" \"%1\"").as_str()),
                "{verb}"
            );
            assert_eq!(text(root, verb, "DelegateExecute").as_deref(), Some(""));
        }
        assert_eq!(text(root, ADVANCED, HOTKEYS).as_deref(), Some("E"));
        assert_eq!(text(root, RECORD, "stub").as_deref(), Some(STUB));
        assert_eq!(text(root, RECORD, "files").as_deref(), Some(FILES));
        assert_eq!(
            takeover.status(),
            TakeoverStatus {
                folders: true,
                win_e: true,
                tray_holds_win_e: true
            }
        );
    }

    #[test]
    fn restore_puts_back_previous_values_exactly() {
        let (sandbox, takeover) = sandbox("restore");
        let root = &sandbox.0;
        // Stock-like values a machine might have, an expandable string among them, and a
        // hotkey letter another app added.
        let folder = FOLDER_VERBS[0];
        let stock_command = RegValue {
            kind: 2,
            data: RegValue::string(r"%SystemRoot%\Explorer.exe").data,
        };
        let stock_handler = RegValue::string("{11dbb47c-a525-400b-9e80-a54615a090c0}");
        files_win::hkcu_set(&root.path(folder), "", &stock_command).unwrap();
        files_win::hkcu_set(&root.path(folder), "DelegateExecute", &stock_handler).unwrap();
        files_win::hkcu_set(&root.path(ADVANCED), HOTKEYS, &RegValue::string("S")).unwrap();
        takeover
            .enable(all(), Path::new(STUB), Path::new(FILES))
            .unwrap();
        assert_eq!(text(root, ADVANCED, HOTKEYS).as_deref(), Some("SE"));
        let report = takeover.restore().unwrap();
        assert_eq!(report.stub.as_deref(), Some(Path::new(STUB)));
        assert_eq!(
            files_win::hkcu_get(&root.path(folder), "").unwrap(),
            Some(stock_command),
            "byte for byte, its type kept"
        );
        assert_eq!(
            files_win::hkcu_get(&root.path(folder), "DelegateExecute").unwrap(),
            Some(stock_handler)
        );
        assert_eq!(
            text(root, ADVANCED, HOTKEYS).as_deref(),
            Some("S"),
            "only Files' letter goes"
        );
        // Keys Files made are gone, so Windows' own defaults show through again.
        assert!(!files_win::hkcu_key_exists(&root.path(WIN_E)));
        for verb in &FOLDER_VERBS[1..] {
            assert!(!files_win::hkcu_key_exists(&root.path(verb)), "{verb}");
        }
        assert!(!files_win::hkcu_key_exists(&root.path(RECORD)));
        assert_eq!(takeover.status(), TakeoverStatus::default());
    }

    #[test]
    fn refuses_values_owned_by_another_app() {
        let (sandbox, takeover) = sandbox("owned");
        let root = &sandbox.0;
        let folder = FOLDER_VERBS[0];
        let other = RegValue::string(r#""C:\Other\app.exe" "%1""#);
        files_win::hkcu_set(&root.path(folder), "", &other).unwrap();
        let refused = takeover
            .enable(all(), Path::new(STUB), Path::new(FILES))
            .unwrap_err();
        match refused {
            TakeoverError::OwnedByOther { key, value } => {
                assert!(key.ends_with(folder), "{key}");
                assert!(value.contains(r"C:\Other\app.exe"), "{value}");
            }
            other => panic!("{other}"),
        }
        assert!(
            !files_win::hkcu_key_exists(&root.path(WIN_E)),
            "nothing written"
        );
        assert!(!files_win::hkcu_key_exists(&root.path(RECORD)));
        assert_eq!(
            files_win::hkcu_get(&root.path(folder), "").unwrap(),
            Some(other)
        );
    }

    #[test]
    fn restore_leaves_values_another_app_took_since() {
        let (sandbox, takeover) = sandbox("taken-since");
        let root = &sandbox.0;
        takeover
            .enable(all(), Path::new(STUB), Path::new(FILES))
            .unwrap();
        // Another file manager takes folders after Files did.
        let directory = FOLDER_VERBS[1];
        let other = RegValue::string(r#""C:\Other\fm.exe" "%1""#);
        files_win::hkcu_set(&root.path(directory), "", &other).unwrap();
        takeover.restore().unwrap();
        assert_eq!(
            files_win::hkcu_get(&root.path(directory), "").unwrap(),
            Some(other),
            "the other app's value stays"
        );
        assert_eq!(text(root, WIN_E, ""), None, "Files' own values went");
    }

    #[test]
    fn a_leftover_stub_value_is_never_put_back() {
        // A takeover whose record was lost left the stub's command behind.
        let (sandbox, takeover) = sandbox("leftover");
        let root = &sandbox.0;
        let leftover = format!("\"{STUB}\" --wine");
        files_win::hkcu_set(&root.path(WIN_E), "", &RegValue::string(&leftover)).unwrap();
        takeover
            .enable(all(), Path::new(STUB), Path::new(FILES))
            .unwrap();
        takeover.restore().unwrap();
        assert_eq!(text(root, WIN_E, ""), None, "Windows' own Win+E again");
    }

    #[test]
    fn snip_on_adds_s_once() {
        let (sandbox, takeover) = sandbox("snip-once");
        let root = &sandbox.0;
        assert!(!takeover.snip_key_taken());
        takeover.take_snip_key().unwrap();
        assert_eq!(text(root, ADVANCED, HOTKEYS).as_deref(), Some("S"));
        assert!(takeover.snip_key_taken());
        takeover.take_snip_key().unwrap();
        assert_eq!(text(root, ADVANCED, HOTKEYS).as_deref(), Some("S"), "once");
    }

    #[test]
    fn snip_off_removes_only_our_letter() {
        let (sandbox, takeover) = sandbox("snip-off");
        let root = &sandbox.0;
        // Win+E held by the tray put an E there first.
        files_win::hkcu_set(&root.path(ADVANCED), HOTKEYS, &RegValue::string("E")).unwrap();
        takeover.take_snip_key().unwrap();
        assert_eq!(text(root, ADVANCED, HOTKEYS).as_deref(), Some("ES"));
        takeover.give_back_snip_key().unwrap();
        assert_eq!(
            text(root, ADVANCED, HOTKEYS).as_deref(),
            Some("E"),
            "Win+E's letter survives"
        );
        assert!(!takeover.snip_key_taken());
        assert!(!files_win::hkcu_key_exists(&root.path(SNIP_RECORD)));
        // An S someone else put there stays theirs.
        files_win::hkcu_set(&root.path(ADVANCED), HOTKEYS, &RegValue::string("SE")).unwrap();
        takeover.take_snip_key().unwrap();
        takeover.give_back_snip_key().unwrap();
        assert_eq!(text(root, ADVANCED, HOTKEYS).as_deref(), Some("SE"));
    }

    #[test]
    fn snip_alone_leaves_no_value_behind() {
        let (sandbox, takeover) = sandbox("snip-alone");
        let root = &sandbox.0;
        takeover.take_snip_key().unwrap();
        takeover.give_back_snip_key().unwrap();
        assert_eq!(
            text(root, ADVANCED, HOTKEYS),
            None,
            "it wasn't there before"
        );
        // Giving back what was never taken changes nothing.
        takeover.give_back_snip_key().unwrap();
        assert_eq!(text(root, ADVANCED, HOTKEYS), None);
    }

    #[test]
    fn restoring_win_e_keeps_the_snip_key() {
        let (sandbox, takeover) = sandbox("snip-and-e");
        let root = &sandbox.0;
        takeover
            .enable(all(), Path::new(STUB), Path::new(FILES))
            .unwrap();
        takeover.take_snip_key().unwrap();
        assert_eq!(text(root, ADVANCED, HOTKEYS).as_deref(), Some("ES"));
        takeover.restore().unwrap();
        assert_eq!(text(root, ADVANCED, HOTKEYS).as_deref(), Some("S"));
        assert!(takeover.snip_key_taken());
    }

    #[test]
    fn disabled_hotkeys_is_never_left_empty() {
        // Win+E's takeover made DisabledHotkeys, the snip key joined it, and both went
        // back, in either order: no empty value stays where none was (A-M13).
        let (sandbox, takeover) = sandbox("never-empty");
        let root = &sandbox.0;
        takeover
            .enable(all(), Path::new(STUB), Path::new(FILES))
            .unwrap();
        takeover.take_snip_key().unwrap();
        takeover.restore().unwrap();
        takeover.give_back_snip_key().unwrap();
        assert_eq!(text(root, ADVANCED, HOTKEYS), None, "Win+E first, then S");
        takeover
            .enable(all(), Path::new(STUB), Path::new(FILES))
            .unwrap();
        takeover.take_snip_key().unwrap();
        takeover.give_back_snip_key().unwrap();
        takeover.restore().unwrap();
        assert_eq!(text(root, ADVANCED, HOTKEYS), None, "S first, then Win+E");
    }

    #[test]
    fn restore_repairs_stub_values_left_without_a_record() {
        let (sandbox, takeover) = sandbox("no-record");
        let root = &sandbox.0;
        takeover
            .enable(all(), Path::new(STUB), Path::new(FILES))
            .unwrap();
        files_win::hkcu_delete_tree(&root.path(RECORD)).unwrap();
        takeover.restore().unwrap();
        assert!(!takeover.status().is_on(), "nothing points at the stub");
        for key in std::iter::once(WIN_E).chain(FOLDER_VERBS) {
            assert_eq!(text(root, key, ""), None, "{key}");
        }
    }
}
