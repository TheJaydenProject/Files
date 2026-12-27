//! The shell's registered "New" types (DESIGN Part II: the New submenu's items are the
//! Windows shell's registered "New" types): each extension's `ShellNew` key, read from
//! the registry's merged classes.

use windows::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    HKEY_CLASSES_ROOT, REG_EXPAND_SZ, REG_SZ, REG_VALUE_TYPE, RRF_RT_ANY, RegEnumKeyExW,
    RegGetValueW,
};
use windows::core::{PCWSTR, PWSTR};

/// What a "New" type makes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellNewKind {
    /// An empty file.
    NullFile,
    /// A file holding these bytes.
    Data(Vec<u8>),
    /// A copy of this template: a full path, or a name in a Templates or ShellNew folder.
    FileName(String),
    /// A program to run, which Files lists, flagged, and never runs.
    Command(String),
    /// A COM handler to run (Shortcut's wizard, by its CLSID): flagged and never run too.
    Handler(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellNewEntry {
    pub extension: String,
    pub kind: ShellNewKind,
}

/// Every extension with a `ShellNew` key, under the extension or under its ProgID.
pub fn shell_new_entries() -> Vec<ShellNewEntry> {
    extensions()
        .into_iter()
        .filter_map(|extension| {
            let mut keys = vec![format!(r"{extension}\ShellNew")];
            if let Some(prog_id) = string_value(&extension, None) {
                keys.push(format!(r"{extension}\{prog_id}\ShellNew"));
            }
            let kind = keys.iter().find_map(|key| kind_at(key))?;
            Some(ShellNewEntry { extension, kind })
        })
        .collect()
}

/// The top-level class keys that name an extension.
fn extensions() -> Vec<String> {
    let mut out = Vec::new();
    let mut name = [0u16; 256];
    for index in 0u32.. {
        let mut len = name.len() as u32;
        // SAFETY: `name` is a live buffer of `len` characters; nothing else is asked for.
        let status = unsafe {
            RegEnumKeyExW(
                HKEY_CLASSES_ROOT,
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
        if status != ERROR_SUCCESS {
            continue;
        }
        let key = String::from_utf16_lossy(&name[..len as usize]);
        if key.starts_with('.') {
            out.push(key);
        }
    }
    out
}

/// What the `ShellNew` key at `key` makes; `None` when it isn't there. A Command or a
/// Handler wins, so one is always flagged.
fn kind_at(key: &str) -> Option<ShellNewKind> {
    if let Some(command) = string_value(key, Some("Command")) {
        return Some(ShellNewKind::Command(command));
    }
    if let Some(handler) = string_value(key, Some("Handler")) {
        return Some(ShellNewKind::Handler(handler));
    }
    if let Some(name) = string_value(key, Some("FileName")) {
        return Some(ShellNewKind::FileName(name));
    }
    if let Some((kind, data)) = value(key, Some("Data")) {
        // A string Data value is the file's text; written as UTF-8 here.
        let bytes = if kind == REG_SZ || kind == REG_EXPAND_SZ {
            text_of(&data).into_bytes()
        } else {
            data
        };
        return Some(ShellNewKind::Data(bytes));
    }
    value(key, Some("NullFile")).map(|_| ShellNewKind::NullFile)
}

fn string_value(key: &str, name: Option<&str>) -> Option<String> {
    let (kind, data) = value(key, name)?;
    let text = (kind == REG_SZ || kind == REG_EXPAND_SZ).then(|| text_of(&data))?;
    (!text.is_empty()).then_some(text)
}

fn text_of(data: &[u8]) -> String {
    let units: Vec<u16> = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    String::from_utf16_lossy(&units)
        .trim_end_matches('\0')
        .to_owned()
}

/// A value under `key` in the merged classes (the key's default value when `name` is
/// `None`), with its type; `None` when it isn't there.
fn value(key: &str, name: Option<&str>) -> Option<(REG_VALUE_TYPE, Vec<u8>)> {
    let key_w: Vec<u16> = key.encode_utf16().chain(Some(0)).collect();
    let name_w: Option<Vec<u16>> = name.map(|n| n.encode_utf16().chain(Some(0)).collect());
    let name_ptr = name_w
        .as_ref()
        .map_or(PCWSTR::null(), |n| PCWSTR(n.as_ptr()));
    let mut kind = REG_VALUE_TYPE::default();
    let mut size = 0u32;
    // SAFETY: the names are NUL-terminated and outlive the call; this first call asks only
    // for the value's type and size.
    let status = unsafe {
        RegGetValueW(
            HKEY_CLASSES_ROOT,
            PCWSTR(key_w.as_ptr()),
            name_ptr,
            RRF_RT_ANY,
            Some(&raw mut kind),
            None,
            Some(&raw mut size),
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    // SAFETY: as above, with `data` holding the `size` bytes the first call reported.
    let status = unsafe {
        RegGetValueW(
            HKEY_CLASSES_ROOT,
            PCWSTR(key_w.as_ptr()),
            name_ptr,
            RRF_RT_ANY,
            Some(&raw mut kind),
            Some(data.as_mut_ptr().cast()),
            Some(&raw mut size),
        )
    };
    // A value that grew between the two calls is let go.
    if status != ERROR_SUCCESS {
        return None;
    }
    data.truncate(size as usize);
    Some((kind, data))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(extension: &str) -> ShellNewEntry {
        shell_new_entries()
            .into_iter()
            .find(|e| e.extension.eq_ignore_ascii_case(extension))
            .unwrap_or_else(|| panic!("Windows registers a new {extension}"))
    }

    #[test]
    fn a_new_zip_folder_is_the_bytes_of_an_empty_zip() {
        // Under the extension's ProgID, CompressedFolder, as Explorer keeps it.
        match entry(".zip").kind {
            ShellNewKind::Data(bytes) => assert!(bytes.starts_with(b"PK\x05\x06"), "{bytes:?}"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_new_shortcut_runs_a_handler_so_it_is_flagged() {
        assert!(matches!(entry(".lnk").kind, ShellNewKind::Handler(_)));
    }
}
