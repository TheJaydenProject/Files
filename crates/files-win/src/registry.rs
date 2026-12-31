//! The current user's registry (HKCU), as Files changes it (DESIGN §6.1, §7.11): values
//! read and written raw, with their type, so a value put back is the value that was there.

use std::io;

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, FILETIME, WIN32_ERROR};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_EXPAND_SZ,
    REG_OPTION_NON_VOLATILE, REG_SZ, REG_VALUE_TYPE, RRF_NOEXPAND, RRF_RT_ANY, RegCloseKey,
    RegCreateKeyExW, RegDeleteKeyValueW, RegDeleteKeyW, RegDeleteTreeW, RegGetValueW,
    RegOpenKeyExW, RegQueryInfoKeyW, RegSetValueExW,
};
use windows_core::PCWSTR;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn checked(e: WIN32_ERROR) -> io::Result<()> {
    if e == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(e.0 as i32))
    }
}

/// A registry value as stored: its type (REG_SZ is 1) and its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegValue {
    pub kind: u32,
    pub data: Vec<u8>,
}

impl RegValue {
    /// A REG_SZ string, as Windows stores one: UTF-16 with its NUL.
    pub fn string(text: &str) -> RegValue {
        RegValue {
            kind: REG_SZ.0,
            data: wide(text)
                .iter()
                .flat_map(|unit| unit.to_le_bytes())
                .collect(),
        }
    }

    /// The text of a REG_SZ or REG_EXPAND_SZ value, unexpanded; None for other types.
    pub fn as_text(&self) -> Option<String> {
        if self.kind != REG_SZ.0 && self.kind != REG_EXPAND_SZ.0 {
            return None;
        }
        let units: Vec<u16> = self
            .data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .take_while(|&unit| unit != 0)
            .collect();
        Some(String::from_utf16_lossy(&units))
    }
}

/// Closes a key on drop.
struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the key was opened here and is closed once.
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

/// The value `name` of HKEY_CLASSES_ROOT\`key` as text ("" is the default value; the
/// classes Windows merges from the machine's and the user's); None when it isn't there or
/// isn't text.
pub fn hkcr_text(key: &str, name: &str) -> Option<String> {
    get_value(HKEY_CLASSES_ROOT, key, name)
        .ok()
        .flatten()
        .and_then(|value| value.as_text())
}

/// The value `name` under HKCU\`key` ("" is the key's default value); None when the key
/// or the value isn't there.
pub fn hkcu_get(key: &str, name: &str) -> io::Result<Option<RegValue>> {
    get_value(HKEY_CURRENT_USER, key, name)
}

/// The value `name` under `root`\`key`; None when the key or the value isn't there.
fn get_value(root: HKEY, key: &str, name: &str) -> io::Result<Option<RegValue>> {
    let (key, name) = (wide(key), wide(name));
    let (mut kind, mut size) = (REG_VALUE_TYPE::default(), 0u32);
    // SAFETY: both strings are NUL-terminated; this call writes only the type and size.
    let asked = unsafe {
        RegGetValueW(
            root,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_ANY | RRF_NOEXPAND,
            Some(&mut kind),
            None,
            Some(&mut size),
        )
    };
    if asked == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    checked(asked)?;
    let mut data = vec![0u8; size as usize];
    // SAFETY: `data` holds `size` bytes.
    let read = unsafe {
        RegGetValueW(
            root,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_ANY | RRF_NOEXPAND,
            Some(&mut kind),
            Some(data.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if read == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    checked(read)?;
    data.truncate(size as usize);
    Ok(Some(RegValue { kind: kind.0, data }))
}

/// Sets the value `name` under HKCU\`key`, making the key when it isn't there.
pub fn hkcu_set(key: &str, name: &str, value: &RegValue) -> io::Result<()> {
    let (path, name) = (wide(key), wide(name));
    let mut opened = HKEY::default();
    // SAFETY: `path` is NUL-terminated; the handle is written through a valid pointer and
    // closed by `Key`.
    checked(unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(path.as_ptr()),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut opened,
            None,
        )
    })?;
    let opened = Key(opened);
    // SAFETY: the key is open for setting values; `name` and the data outlive the call.
    checked(unsafe {
        RegSetValueExW(
            opened.0,
            PCWSTR(name.as_ptr()),
            None,
            REG_VALUE_TYPE(value.kind),
            Some(&value.data),
        )
    })
}

/// Removes the value `name` under HKCU\`key`; a value already gone is no error.
pub fn hkcu_delete_value(key: &str, name: &str) -> io::Result<()> {
    let (key, name) = (wide(key), wide(name));
    // SAFETY: both strings are NUL-terminated.
    let deleted = unsafe {
        RegDeleteKeyValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
        )
    };
    if deleted == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    checked(deleted)
}

/// Removes HKCU\`key` with everything under it; a key already gone is no error.
pub fn hkcu_delete_tree(key: &str) -> io::Result<()> {
    let key = wide(key);
    // SAFETY: `key` is NUL-terminated.
    let deleted = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr())) };
    if deleted == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    checked(deleted)
}

/// Removes HKCU\`key` only when it holds no keys and no values; one that holds anything
/// stays, which is no error. (RegDeleteKeyW alone would take a key's values with it.)
pub fn hkcu_delete_key_if_empty(key: &str) -> io::Result<()> {
    let key = wide(key);
    let mut opened = HKEY::default();
    // SAFETY: `key` is NUL-terminated; a key opened is closed by `Key`.
    let found = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            None,
            KEY_READ,
            &mut opened,
        )
    };
    if found == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    checked(found)?;
    let opened = Key(opened);
    let (mut subkeys, mut values) = (0u32, 0u32);
    // SAFETY: the key is open for reading; only the two counts are written.
    checked(unsafe {
        RegQueryInfoKeyW(
            opened.0,
            None,
            None,
            None,
            Some(&mut subkeys),
            None,
            None,
            Some(&mut values),
            None,
            None,
            None,
            None,
        )
    })?;
    drop(opened);
    if subkeys > 0 || values > 0 {
        return Ok(());
    }
    // SAFETY: `key` is NUL-terminated.
    let deleted = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr())) };
    if deleted == ERROR_SUCCESS || deleted == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    checked(deleted)
}

/// When HKCU\`key` (or a value in it) was last written, as a FILETIME (100 ns units since
/// 1601); None when it isn't there.
pub fn hkcu_key_written(key: &str) -> Option<u64> {
    let key = wide(key);
    let mut opened = HKEY::default();
    // SAFETY: `key` is NUL-terminated; a key opened is closed by `Key`.
    let found = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            None,
            KEY_READ,
            &mut opened,
        )
    };
    if found != ERROR_SUCCESS {
        return None;
    }
    let opened = Key(opened);
    let mut written = FILETIME::default();
    // SAFETY: the key is open for reading; only the last-write time is written.
    let asked = unsafe {
        RegQueryInfoKeyW(
            opened.0,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            Some(&mut written),
        )
    };
    (asked == ERROR_SUCCESS)
        .then(|| (u64::from(written.dwHighDateTime) << 32) | u64::from(written.dwLowDateTime))
}

/// Whether HKCU\`key` is there.
pub fn hkcu_key_exists(key: &str) -> bool {
    let key = wide(key);
    let mut opened = HKEY::default();
    // SAFETY: `key` is NUL-terminated; a key opened is closed by `Key`.
    let found = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            None,
            KEY_READ,
            &mut opened,
        )
    };
    if found != ERROR_SUCCESS {
        return false;
    }
    drop(Key(opened));
    true
}

/// The names of the keys directly under HKCU\`key`; none when it isn't there (WSL's
/// distros under Lxss, B-29; tests' sandboxes).
pub fn hkcu_subkeys(key: &str) -> io::Result<Vec<String>> {
    use windows::Win32::Foundation::ERROR_NO_MORE_ITEMS;
    use windows::Win32::System::Registry::RegEnumKeyExW;
    use windows_core::PWSTR;
    let key = wide(key);
    let mut opened = HKEY::default();
    // SAFETY: `key` is NUL-terminated; a key opened is closed by `Key`.
    let found = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            None,
            KEY_READ,
            &mut opened,
        )
    };
    if found == ERROR_FILE_NOT_FOUND {
        return Ok(Vec::new());
    }
    checked(found)?;
    let opened = Key(opened);
    let mut names = Vec::new();
    // Key names are at most 255 characters.
    let mut name = [0u16; 256];
    for index in 0u32.. {
        let mut len = name.len() as u32;
        // SAFETY: the key is open for reading; `name` is a live buffer of `len` characters.
        let status = unsafe {
            RegEnumKeyExW(
                opened.0,
                index,
                Some(PWSTR(name.as_mut_ptr())),
                &raw mut len,
                None,
                None,
                None,
                None,
            )
        };
        if status == ERROR_NO_MORE_ITEMS {
            break;
        }
        checked(status)?;
        names.push(String::from_utf16_lossy(&name[..len as usize]));
    }
    Ok(names)
}

/// Registry sandboxes for tests, Files' own and other crates': built for tests and the
/// `test-support` feature only, never into Files itself, as the first one made sweeps
/// keys (review H7).
#[cfg(any(test, feature = "test-support"))]
mod sandbox {
    use std::io;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Once, OnceLock};

    use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;

    use super::{hkcu_delete_tree, hkcu_key_written, hkcu_subkeys};

    /// The key tests' sandboxes share. Tests never remove it: removing it while it looked
    /// empty raced with another test making its sandbox there (error 1018, a key marked
    /// for deletion), in this process or another worktree's.
    const TEST_SANDBOXES: &str = r"Software\TheJaydenProject\Files\Test";

    /// A day in FILETIME's 100 ns units.
    pub(super) const DAY: u64 = 24 * 60 * 60 * 10_000_000;

    /// Removes the keys directly under HKCU\`parent` last written more than a day before
    /// `now` (a FILETIME), with everything in them.
    pub(super) fn remove_keys_older_than_a_day(parent: &str, now: u64) -> io::Result<()> {
        for name in hkcu_subkeys(parent)? {
            let key = format!(r"{parent}\{name}");
            if hkcu_key_written(&key).is_some_and(|written| now.saturating_sub(written) > DAY) {
                hkcu_delete_tree(&key)?;
            }
        }
        Ok(())
    }

    /// A key of its own for a test to write in, under
    /// HKCU\Software\TheJaydenProject\Files\Test: `<name>-<process id>-<when this process
    /// made its first>-<count>`, so sandboxes made at once, in one process or in many,
    /// never share a key, and a dead process with the same id can't have left one there.
    /// Remove it with `hkcu_delete_tree` and nothing more: the key above it is shared. A
    /// process's first call clears the sandboxes runs that crashed left more than a day
    /// ago.
    pub fn test_sandbox(name: &str) -> String {
        static SWEPT: Once = Once::new();
        static STAMP: OnceLock<String> = OnceLock::new();
        static MADE: AtomicU64 = AtomicU64::new(0);
        // SAFETY: GetSystemTimeAsFileTime only returns the time.
        let now = unsafe { GetSystemTimeAsFileTime() };
        let now = (u64::from(now.dwHighDateTime) << 32) | u64::from(now.dwLowDateTime);
        SWEPT.call_once(|| {
            // Best effort: another process may be sweeping the same key at once, and what
            // it leaves is swept next time. A live test's sandbox is never a day old.
            let _ = remove_keys_older_than_a_day(TEST_SANDBOXES, now);
        });
        let stamp = STAMP.get_or_init(|| format!("{}-{now:x}", std::process::id()));
        let count = MADE.fetch_add(1, Ordering::Relaxed);
        format!(r"{TEST_SANDBOXES}\{name}-{stamp}-{count}")
    }
}

#[cfg(any(test, feature = "test-support"))]
pub use sandbox::test_sandbox;

#[cfg(test)]
mod tests {
    use super::sandbox::{DAY, remove_keys_older_than_a_day};
    use super::*;

    /// A key of the test's own, removed however the test ends.
    struct Sandbox(String);

    impl Sandbox {
        fn new(test: &str) -> Sandbox {
            Sandbox(test_sandbox(test))
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = hkcu_delete_tree(&self.0);
        }
    }

    #[test]
    fn every_sandbox_has_a_key_of_its_own() {
        let (first, second) = (test_sandbox("same"), test_sandbox("same"));
        assert_ne!(first, second);
        assert!(
            first.starts_with(r"Software\TheJaydenProject\Files\Test\same-"),
            "{first}"
        );
    }

    #[test]
    fn only_keys_left_more_than_a_day_ago_are_swept() {
        let guard = Sandbox::new("sweep");
        let left = format!(r"{}\left", guard.0);
        hkcu_set(&left, "x", &RegValue::string("x")).unwrap();
        let written = hkcu_key_written(&left).unwrap();
        remove_keys_older_than_a_day(&guard.0, written + DAY).unwrap();
        assert!(hkcu_key_exists(&left), "a day old to the tick: kept");
        remove_keys_older_than_a_day(&guard.0, written + DAY + 1).unwrap();
        assert!(!hkcu_key_exists(&left), "older than a day: gone");
    }

    #[test]
    fn a_key_holding_a_value_is_not_empty() {
        let guard = Sandbox::new("empty");
        let sandbox = guard.0.clone();
        let key = format!(r"{sandbox}\held");
        hkcu_set(&key, "kept", &RegValue::string("x")).unwrap();
        hkcu_delete_key_if_empty(&key).unwrap();
        assert!(hkcu_key_exists(&key), "a value keeps its key");
        hkcu_delete_key_if_empty(&sandbox).unwrap();
        assert!(hkcu_key_exists(&sandbox), "a subkey keeps its parent");
        hkcu_delete_value(&key, "kept").unwrap();
        hkcu_delete_key_if_empty(&key).unwrap();
        assert!(!hkcu_key_exists(&key), "empty now, so it goes");
    }

    #[test]
    fn values_go_in_and_come_back_with_their_type() {
        let guard = Sandbox::new("registry");
        let sandbox = guard.0.clone();
        let key = format!(r"{sandbox}\a\b");
        assert_eq!(hkcu_get(&key, "").unwrap(), None, "nothing there yet");
        assert!(!hkcu_key_exists(&key));
        hkcu_set(&key, "", &RegValue::string(r#""C:\x\files.exe" --capture"#)).unwrap();
        let expand = RegValue {
            kind: REG_EXPAND_SZ.0,
            data: RegValue::string(r"%LOCALAPPDATA%\x").data,
        };
        hkcu_set(&key, "expand", &expand).unwrap();
        assert!(hkcu_key_exists(&key));
        let default = hkcu_get(&key, "").unwrap().unwrap();
        assert_eq!(
            default.as_text().as_deref(),
            Some(r#""C:\x\files.exe" --capture"#)
        );
        assert_eq!(
            hkcu_get(&key, "expand").unwrap(),
            Some(expand),
            "unexpanded, its type kept"
        );
        hkcu_delete_value(&key, "expand").unwrap();
        hkcu_delete_value(&key, "expand").unwrap();
        assert_eq!(hkcu_get(&key, "expand").unwrap(), None);
        hkcu_delete_tree(&sandbox).unwrap();
        hkcu_delete_tree(&sandbox).unwrap();
        assert!(!hkcu_key_exists(&sandbox));
    }
}
