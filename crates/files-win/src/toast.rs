//! Windows toasts (DESIGN B-24): Files' app id registered for the current user, so
//! Windows shows its name on a toast without a Start menu shortcut, and the toast itself.

use std::io;
use std::path::Path;

use windows::Data::Xml::Dom::XmlDocument;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::Win32::Foundation::{ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
    RRF_RT_REG_SZ, RegCloseKey, RegCreateKeyExW, RegGetValueW, RegSetValueExW,
};
use windows_core::{HSTRING, PCWSTR};

/// Where Windows looks up an app id's name for an app with no Start menu shortcut.
const APP_IDS: &str = r"Software\Classes\AppUserModelId";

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

/// Closes a registry key.
struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the key was opened by RegCreateKeyExW and is closed once, here.
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

/// Registers `app_id` under HKCU\Software\Classes\AppUserModelId with `display_name` and
/// the picture at `icon` (IconUri), which Windows shows on the app's toasts. Only a value
/// that differs is written; whether any was.
pub fn register_app_id(app_id: &str, display_name: &str, icon: Option<&Path>) -> io::Result<bool> {
    let path = wide(&format!(r"{APP_IDS}\{app_id}"));
    let mut key = HKEY::default();
    // SAFETY: `path` is NUL-terminated; the key handle is written through a valid pointer
    // and closed by `Key`.
    checked(unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(path.as_ptr()),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_QUERY_VALUE | KEY_SET_VALUE,
            None,
            &mut key,
            None,
        )
    })?;
    let key = Key(key);
    let icon = icon.map(Path::to_string_lossy);
    let mut wrote = false;
    for (name, value) in [
        ("DisplayName", Some(display_name)),
        ("IconUri", icon.as_deref()),
    ] {
        let Some(value) = value else {
            continue;
        };
        if string_value(&key, name).as_deref() != Some(value) {
            set_string(&key, name, value)?;
            wrote = true;
        }
    }
    Ok(wrote)
}

/// The REG_SZ value `name` under `key`; None when it's missing or not a string.
fn string_value(key: &Key, name: &str) -> Option<String> {
    let name = wide(name);
    let mut size = 0u32;
    // SAFETY: the key is open for queries; this call only writes the value's size.
    let asked = unsafe {
        RegGetValueW(
            key.0,
            PCWSTR::null(),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
    };
    if asked != ERROR_SUCCESS {
        return None;
    }
    let mut buffer = vec![0u16; (size as usize).div_ceil(2)];
    // SAFETY: `buffer` holds at least `size` bytes.
    let read = unsafe {
        RegGetValueW(
            key.0,
            PCWSTR::null(),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if read != ERROR_SUCCESS {
        return None;
    }
    let units = (size as usize / 2).saturating_sub(1);
    Some(String::from_utf16_lossy(&buffer[..units]))
}

/// Sets the REG_SZ value `name` under `key` to `value`.
fn set_string(key: &Key, name: &str, value: &str) -> io::Result<()> {
    let name = wide(name);
    let data: Vec<u8> = wide(value)
        .iter()
        .flat_map(|unit| unit.to_le_bytes())
        .collect();
    // SAFETY: the key is open for setting values; `name` and `data` (a NUL-terminated
    // UTF-16 string, as REG_SZ wants) outlive the call.
    checked(unsafe { RegSetValueExW(key.0, PCWSTR(name.as_ptr()), None, REG_SZ, Some(&data)) })
}

/// Shows a toast from `app_id`: `title` on the first line, `body` under it. The thread
/// must be in a COM apartment.
pub fn show_toast(app_id: &str, title: &str, body: &str) -> io::Result<()> {
    let document = XmlDocument::new()?;
    document.LoadXml(&HSTRING::from(toast_xml(title, body)))?;
    let toast = ToastNotification::CreateToastNotification(&document)?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(app_id))?.Show(&toast)?;
    Ok(())
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// The toast's XML, its text escaped.
fn toast_xml(title: &str, body: &str) -> String {
    format!(
        "<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual></toast>",
        escape(title),
        escape(body)
    )
}

#[cfg(test)]
use windows::Win32::System::Registry::RegDeleteTreeW;

#[cfg(test)]
fn read_value(app_id: &str, name: &str) -> Option<String> {
    let path = wide(&format!(r"{APP_IDS}\{app_id}"));
    let value = wide(name);
    let mut buffer = [0u16; 256];
    let mut size = (buffer.len() * 2) as u32;
    // SAFETY: the strings are NUL-terminated; `buffer` holds `size` bytes.
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(path.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if read != ERROR_SUCCESS {
        return None;
    }
    let units = (size as usize / 2).saturating_sub(1);
    Some(String::from_utf16_lossy(&buffer[..units]))
}

#[cfg(test)]
fn remove_app_id(app_id: &str) {
    let path = wide(&format!(r"{APP_IDS}\{app_id}"));
    // SAFETY: `path` is NUL-terminated; only the test's own key is removed.
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(path.as_ptr()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toast_text_is_escaped() {
        let xml = toast_xml("Copy finished", "“a<b>” & 2 more");
        assert!(xml.contains("<text>Copy finished</text>"), "{xml}");
        assert!(
            xml.contains("<text>“a&lt;b&gt;” &amp; 2 more</text>"),
            "{xml}"
        );
        assert!(xml.starts_with("<toast>") && xml.ends_with("</toast>"));
    }

    #[test]
    fn an_app_id_is_registered_for_this_user() {
        let id = format!(
            "io.github.thejaydenproject.files.test-{}",
            std::process::id()
        );
        register_app_id(&id, "Files test", None).unwrap();
        assert_eq!(
            read_value(&id, "DisplayName").as_deref(),
            Some("Files test")
        );
        remove_app_id(&id);
        assert_eq!(read_value(&id, "DisplayName"), None);
    }

    #[test]
    fn an_app_id_carries_its_icon_and_is_left_alone_once_registered() {
        let id = format!(
            "io.github.thejaydenproject.files.test-icon-{}",
            std::process::id()
        );
        /// Takes the test's key away however the test ends.
        struct Removed(String);
        impl Drop for Removed {
            fn drop(&mut self) {
                remove_app_id(&self.0);
            }
        }
        let _removed = Removed(id.clone());
        let icon = Path::new(r"C:\Files test\app-icon.png");
        assert!(
            register_app_id(&id, "Files test", Some(icon)).unwrap(),
            "written the first time"
        );
        assert_eq!(
            read_value(&id, "IconUri").as_deref(),
            Some(r"C:\Files test\app-icon.png"),
            "the picture Windows shows on the toasts"
        );
        assert!(
            !register_app_id(&id, "Files test", Some(icon)).unwrap(),
            "left alone when nothing changed"
        );
    }
}
