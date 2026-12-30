//! Putting Explorer back from the undo record (DESIGN §7.11), as files-shell's
//! `Takeover::restore` does, with plain registry calls: the stub has to stay tiny, so it
//! can't link files-shell. A test restores a record files-shell wrote, so the two can't
//! drift apart.

use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
    RRF_NOEXPAND, RRF_RT_ANY, RegCloseKey, RegCreateKeyExW, RegDeleteKeyValueW, RegDeleteKeyW,
    RegDeleteTreeW, RegGetValueW, RegOpenKeyExW, RegQueryInfoKeyW, RegSetValueExW,
};

pub const RECORD: &str = r"Software\TheJaydenProject\Files\WinE";
/// The snip key's record, as files-shell's SNIP_RECORD names it.
const SNIP_RECORD: &str = r"Software\TheJaydenProject\Files\Snip";
const ADVANCED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const HOTKEYS: &str = "DisabledHotkeys";
/// Win+E's command and folder opening's, as files-shell's WIN_E and FOLDER_VERBS name them.
const TARGETS: [&str; 4] = [
    r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow\command",
    r"Software\Classes\Folder\shell\open\command",
    r"Software\Classes\Directory\shell\open\command",
    r"Software\Classes\Drive\shell\open\command",
];

fn names_stub(text: &str) -> bool {
    text.to_ascii_lowercase().contains("files-open.exe")
}

/// Whether the value takeover wrote as `name` is still its own: the stub's command, or its
/// empty DelegateExecute. Gone is fine too.
fn still_files(path: &str, name: &str) -> bool {
    match text(path, name) {
        None => true,
        Some(now) if name.is_empty() => names_stub(&now),
        Some(now) if name.eq_ignore_ascii_case("DelegateExecute") => now.is_empty(),
        Some(_) => true,
    }
}

/// Restore without a record: the commands that name the stub go, with the empty
/// DelegateExecute beside them, then their keys while empty.
fn repair(root: &str) {
    for key in TARGETS {
        let path = format!("{root}{key}");
        if !text(&path, "").is_some_and(|now| names_stub(&now)) {
            continue;
        }
        delete_value(&path, "");
        if text(&path, "DelegateExecute").is_some_and(|now| now.is_empty()) {
            delete_value(&path, "DelegateExecute");
        }
        let mut emptied = key;
        while !matches!(emptied, r"Software\Classes" | r"Software\Classes\CLSID") {
            delete_if_empty(&format!("{root}{emptied}"));
            match emptied.rsplit_once('\\') {
                Some((parent, _)) => emptied = parent,
                None => break,
            }
        }
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The value `name` under HKCU\`key`: its type and bytes.
fn get(key: &str, name: &str) -> Option<(u32, Vec<u8>)> {
    let (key, name) = (wide(key), wide(name));
    let (mut kind, mut size) = (0u32, 0u32);
    // SAFETY: both strings are NUL-terminated; this call writes only the type and size.
    let asked = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_ANY | RRF_NOEXPAND,
            &mut kind,
            null_mut(),
            &mut size,
        )
    };
    if asked != ERROR_SUCCESS {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    // SAFETY: `data` holds `size` bytes.
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_ANY | RRF_NOEXPAND,
            &mut kind,
            data.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if read != ERROR_SUCCESS {
        return None;
    }
    data.truncate(size as usize);
    Some((kind, data))
}

/// A REG_SZ or REG_EXPAND_SZ value's text.
pub fn text(key: &str, name: &str) -> Option<String> {
    let (_, data) = get(key, name)?;
    let units: Vec<u16> = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .take_while(|&unit| unit != 0)
        .collect();
    Some(String::from_utf16_lossy(&units))
}

fn number(key: &str, name: &str) -> u32 {
    get(key, name)
        .and_then(|(_, data)| data.get(..4)?.try_into().ok())
        .map_or(0, u32::from_le_bytes)
}

fn set(key: &str, name: &str, kind: u32, data: &[u8]) {
    let (path, name) = (wide(key), wide(name));
    let mut opened: HKEY = null_mut();
    // SAFETY: the strings are NUL-terminated; a key opened is closed below; `data` outlives
    // the call.
    unsafe {
        let made = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            path.as_ptr(),
            0,
            null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            null(),
            &mut opened,
            null_mut(),
        );
        if made != ERROR_SUCCESS {
            return;
        }
        let size = u32::try_from(data.len()).unwrap_or(0);
        RegSetValueExW(opened, name.as_ptr(), 0, kind, data.as_ptr(), size);
        RegCloseKey(opened);
    }
}

fn delete_value(key: &str, name: &str) {
    let (key, name) = (wide(key), wide(name));
    // SAFETY: both strings are NUL-terminated.
    unsafe {
        RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr());
    }
}

/// Removes HKCU\`key` when it holds no keys and no values.
fn delete_if_empty(key: &str) {
    let key = wide(key);
    let mut opened: HKEY = null_mut();
    let (mut subkeys, mut values) = (0u32, 0u32);
    // SAFETY: `key` is NUL-terminated; a key opened is closed before the delete; only the
    // two counts are written.
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, key.as_ptr(), 0, KEY_READ, &mut opened) != ERROR_SUCCESS
        {
            return;
        }
        let counted = RegQueryInfoKeyW(
            opened,
            null_mut(),
            null_mut(),
            null(),
            &mut subkeys,
            null_mut(),
            null_mut(),
            &mut values,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
        );
        RegCloseKey(opened);
        if counted == ERROR_SUCCESS && subkeys == 0 && values == 0 {
            RegDeleteKeyW(HKEY_CURRENT_USER, key.as_ptr());
        }
    }
}

fn delete_tree(key: &str) {
    let key = wide(key);
    // SAFETY: `key` is NUL-terminated.
    unsafe {
        RegDeleteTreeW(HKEY_CURRENT_USER, key.as_ptr());
    }
}

/// Takes each of `added` out of DisabledHotkeys under `root`, once; an empty value goes,
/// so none is left where none was (A-M13).
fn take_out_hotkeys(root: &str, added: &str) {
    if added.is_empty() {
        return;
    }
    let advanced = format!("{root}{ADVANCED}");
    let mut kept: Vec<char> = text(&advanced, HOTKEYS)
        .unwrap_or_default()
        .chars()
        .collect();
    for letter in added.chars() {
        if let Some(at) = kept.iter().position(|c| c.eq_ignore_ascii_case(&letter)) {
            kept.remove(at);
        }
    }
    let kept: String = kept.into_iter().collect();
    if kept.is_empty() {
        delete_value(&advanced, HOTKEYS);
    } else {
        let data: Vec<u8> = wide(&kept)
            .iter()
            .flat_map(|unit| unit.to_le_bytes())
            .collect();
        set(&advanced, HOTKEYS, REG_SZ, &data);
    }
}

/// The vendor keys go once nothing is left in them.
fn forget_vendor_keys(root: &str) {
    for vendor in [
        r"Software\TheJaydenProject\Files",
        r"Software\TheJaydenProject",
    ] {
        delete_if_empty(&format!("{root}{vendor}"));
    }
}

/// Gives back the S the snip key added to DisabledHotkeys, so Win+S and Win+Shift+S work
/// again (B-I3), and forgets its record.
fn give_back_snip(root: &str) {
    let record = format!("{root}{SNIP_RECORD}");
    let Some(added) = text(&record, "added") else {
        return;
    };
    take_out_hotkeys(root, &added);
    delete_tree(&record);
    forget_vendor_keys(root);
}

/// Puts back what the record under `root` says (`root` is "" for HKCU itself), removes the
/// keys takeover made and the hotkey letters it and the snip key added, and forgets the
/// records.
pub fn restore(root: &str) {
    give_back_snip(root);
    let record = format!("{root}{RECORD}");
    if get(&record, "count").is_none() {
        return repair(root);
    }
    for i in 0..number(&record, "count") {
        let key = text(&record, &format!("v{i}.key"));
        let name = text(&record, &format!("v{i}.name"));
        let (Some(key), Some(name)) = (key, name) else {
            continue;
        };
        let path = format!("{root}{key}");
        // A value another app has taken since stays theirs.
        if !still_files(&path, &name) {
            continue;
        }
        if number(&record, &format!("v{i}.had")) == 1 {
            let data = get(&record, &format!("v{i}.data")).map_or_else(Vec::new, |(_, d)| d);
            set(&path, &name, number(&record, &format!("v{i}.kind")), &data);
        } else {
            delete_value(&path, &name);
        }
    }
    take_out_hotkeys(root, &text(&record, "hotkeys_added").unwrap_or_default());
    // Keys takeover made go again, deepest first, while nothing else is in them.
    for j in 0..number(&record, "created") {
        if let Some(key) = text(&record, &format!("c{j}")) {
            delete_if_empty(&format!("{root}{key}"));
        }
    }
    delete_tree(&record);
    forget_vendor_keys(root);
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use files_shell::{ADVANCED, FOLDER_VERBS, HOTKEYS, RegRoot, Takeover, TakeoverOptions, WIN_E};
    use files_win::RegValue;

    use super::*;

    /// Removes the test's sandbox however the test ends.
    struct Sandbox(RegRoot);

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = self.0.remove_sandbox();
        }
    }

    #[test]
    fn the_stub_restores_what_takeover_recorded() {
        let sandbox = Sandbox(RegRoot::sandbox(&format!("stub-{}", std::process::id())));
        let root = &sandbox.0;
        let folder = FOLDER_VERBS[0];
        let stock = RegValue {
            kind: 2,
            data: RegValue::string(r"%SystemRoot%\Explorer.exe").data,
        };
        files_win::hkcu_set(&root.path(folder), "", &stock).unwrap();
        files_win::hkcu_set(&root.path(ADVANCED), HOTKEYS, &RegValue::string("S")).unwrap();
        let options = TakeoverOptions {
            folders: true,
            win_e: true,
            tray_holds_win_e: true,
        };
        Takeover::new(root.clone())
            .enable(
                options,
                Path::new(r"C:\x\files-open.exe"),
                Path::new(r"C:\x\files.exe"),
            )
            .unwrap();
        restore(&root.path(""));
        assert_eq!(
            files_win::hkcu_get(&root.path(folder), "").unwrap(),
            Some(stock)
        );
        assert_eq!(
            files_win::hkcu_get(&root.path(folder), "DelegateExecute").unwrap(),
            None
        );
        assert_eq!(text(&root.path(ADVANCED), HOTKEYS).as_deref(), Some("S"));
        assert!(!files_win::hkcu_key_exists(&root.path(WIN_E)));
        assert!(!files_win::hkcu_key_exists(&root.path(RECORD)));
    }

    #[test]
    fn the_stub_gives_back_the_snip_key_too() {
        // Files deleted without its uninstaller, with Win+E held by the tray and the snip
        // key on: the stub puts Explorer back and gives back the S as well, so Win+S and
        // Win+Shift+S work again, and leaves no empty DisabledHotkeys (B-I3, A-M13).
        let sandbox = Sandbox(RegRoot::sandbox(&format!(
            "stub-snip-{}",
            std::process::id()
        )));
        let root = &sandbox.0;
        let hold_win_e = || {
            let options = TakeoverOptions {
                folders: true,
                win_e: true,
                tray_holds_win_e: true,
            };
            Takeover::new(root.clone())
                .enable(
                    options,
                    Path::new(r"C:\x\files-open.exe"),
                    Path::new(r"C:\x\files.exe"),
                )
                .unwrap();
        };
        hold_win_e();
        Takeover::new(root.clone()).take_snip_key().unwrap();
        assert_eq!(text(&root.path(ADVANCED), HOTKEYS).as_deref(), Some("ES"));
        restore(&root.path(""));
        assert_eq!(text(&root.path(ADVANCED), HOTKEYS), None);
        assert!(!files_win::hkcu_key_exists(
            &root.path(files_shell::SNIP_RECORD)
        ));
        // An S that was there before Files stays.
        files_win::hkcu_set(&root.path(ADVANCED), HOTKEYS, &RegValue::string("S")).unwrap();
        hold_win_e();
        Takeover::new(root.clone()).take_snip_key().unwrap();
        restore(&root.path(""));
        assert_eq!(text(&root.path(ADVANCED), HOTKEYS).as_deref(), Some("S"));
    }

    fn enable_all(root: &RegRoot) {
        let options = TakeoverOptions {
            folders: true,
            win_e: true,
            tray_holds_win_e: false,
        };
        Takeover::new(root.clone())
            .enable(
                options,
                Path::new(r"C:\x\files-open.exe"),
                Path::new(r"C:\x\files.exe"),
            )
            .unwrap();
    }

    #[test]
    fn the_stub_knows_the_keys_takeover_writes() {
        assert_eq!(TARGETS[0], WIN_E);
        assert_eq!(TARGETS[1..], FOLDER_VERBS);
        assert_eq!(SNIP_RECORD, files_shell::SNIP_RECORD);
    }

    #[test]
    fn the_stub_leaves_values_another_app_took_since() {
        let sandbox = Sandbox(RegRoot::sandbox(&format!(
            "stub-taken-{}",
            std::process::id()
        )));
        let root = &sandbox.0;
        enable_all(root);
        let directory = FOLDER_VERBS[1];
        let other = RegValue::string(r#""C:\Other\fm.exe" "%1""#);
        files_win::hkcu_set(&root.path(directory), "", &other).unwrap();
        restore(&root.path(""));
        assert_eq!(
            files_win::hkcu_get(&root.path(directory), "").unwrap(),
            Some(other)
        );
        assert!(!files_win::hkcu_key_exists(&root.path(WIN_E)));
    }

    #[test]
    fn the_stub_repairs_what_points_at_it_without_a_record() {
        let sandbox = Sandbox(RegRoot::sandbox(&format!(
            "stub-norecord-{}",
            std::process::id()
        )));
        let root = &sandbox.0;
        enable_all(root);
        files_win::hkcu_delete_tree(&root.path(RECORD)).unwrap();
        restore(&root.path(""));
        assert!(!Takeover::new(root.clone()).status().is_on());
        for key in std::iter::once(WIN_E).chain(FOLDER_VERBS) {
            assert_eq!(
                files_win::hkcu_get(&root.path(key), "").unwrap(),
                None,
                "{key}"
            );
        }
    }
}
