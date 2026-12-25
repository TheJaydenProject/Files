//! The `files-icon` URLs the window loads icons from. On Windows, Tauri serves the
//! `files-icon://` protocol at `http://files-icon.localhost/`.

use std::path::PathBuf;

use crate::IconSpec;

const SIZE_DEFAULT: u32 = 16;
const SIZE_MIN: u32 = 16;
const SIZE_MAX: u32 = 256;

/// Only these files show icons of their own; every other file shows its type's icon,
/// so a page can't use the protocol to look at arbitrary paths.
const OWN_ICONS: [&str; 3] = ["exe", "ico", "lnk"];

/// Reads a URL's path and query: `/ext/.pdf`, `/folder`, `/drive/C`, or
/// `/path/<percent-encoded path>` (programs, icon files and shortcuts only), with
/// `size=N` in the query (16 to 256 pixels, 16 when missing). None for anything else.
pub fn parse_icon_url(path: &str, query: Option<&str>) -> Option<(IconSpec, u32)> {
    let size = query
        .unwrap_or("")
        .split('&')
        .find_map(|pair| pair.strip_prefix("size="))
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(SIZE_DEFAULT)
        .clamp(SIZE_MIN, SIZE_MAX);
    let spec = if let Some(ext) = path.strip_prefix("/ext/") {
        let ext = percent_decode(ext)?;
        let is_extension = ext.is_empty() || (ext.starts_with('.') && !ext.contains(['/', '\\']));
        is_extension.then_some(IconSpec::Extension(ext))?
    } else if path == "/folder" {
        IconSpec::Folder
    } else if let Some(letter) = path.strip_prefix("/drive/") {
        let mut chars = letter.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) if c.is_ascii_alphabetic() => IconSpec::Drive(c.to_ascii_uppercase()),
            _ => return None,
        }
    } else {
        let encoded = path.strip_prefix("/path/")?;
        let path = PathBuf::from(percent_decode(encoded)?);
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        OWN_ICONS
            .contains(&ext.as_str())
            .then_some(IconSpec::Path(path))?
    };
    Some((spec, size))
}

/// `%XX` escapes to bytes, read as UTF-8; None for a broken escape.
fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            out.push(u8::from_str_radix(s.get(at + 1..at + 3)?, 16).ok()?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::IconSpec;

    #[test]
    fn extension_folder_and_drive_urls() {
        assert_eq!(
            parse_icon_url("/ext/.pdf", Some("size=32")),
            Some((IconSpec::Extension(".pdf".into()), 32))
        );
        assert_eq!(
            parse_icon_url("/ext/", Some("size=16")),
            Some((IconSpec::Extension(String::new()), 16))
        );
        assert_eq!(
            parse_icon_url("/folder", Some("size=24")),
            Some((IconSpec::Folder, 24))
        );
        assert_eq!(
            parse_icon_url("/drive/c", Some("size=16")),
            Some((IconSpec::Drive('C'), 16))
        );
    }

    #[test]
    fn a_files_own_icon_only_for_programs_icons_and_shortcuts() {
        assert_eq!(
            parse_icon_url("/path/C%3A%5CApps%5Ctool%20one.EXE", Some("size=16")),
            Some((IconSpec::Path(PathBuf::from(r"C:\Apps\tool one.EXE")), 16))
        );
        for ok in ["a.ico", "a.lnk"] {
            let url = format!("/path/C%3A%5C{ok}");
            assert!(parse_icon_url(&url, None).is_some(), "{ok}");
        }
        assert_eq!(parse_icon_url("/path/C%3A%5Csecret.txt", None), None);
    }

    #[test]
    fn sizes_stay_between_16_and_256_and_bad_urls_are_refused() {
        assert_eq!(
            parse_icon_url("/folder", Some("size=4")).map(|(_, s)| s),
            Some(16)
        );
        assert_eq!(
            parse_icon_url("/folder", Some("size=9000")).map(|(_, s)| s),
            Some(256)
        );
        assert_eq!(parse_icon_url("/folder", None).map(|(_, s)| s), Some(16));
        for bad in [
            "/",
            "/nothing",
            "/drive/",
            "/drive/12",
            "/path/%ZZ.exe",
            "/ext/a/b",
        ] {
            assert_eq!(parse_icon_url(bad, Some("size=16")), None, "{bad}");
        }
    }
}
