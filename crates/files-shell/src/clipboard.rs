//! What Files puts on the clipboard and takes from it (DESIGN Part II): files to copy
//! or move, paths as text, pictures. The clipboard calls themselves live in files-win.

use std::ffi::OsString;
use std::fmt::Write as _;
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use files_win::{ClipFormat, LocalTime};

/// The clipboard as formats and their bytes: Windows', or a test's.
pub trait Clipboard {
    /// The clipboard's data in `format`; None when it holds no such format.
    fn get(&self, format: ClipFormat) -> io::Result<Option<Vec<u8>>>;
    /// Puts `items` on the clipboard in place of what it held; no items empties it.
    fn set(&self, items: &[(ClipFormat, Vec<u8>)]) -> io::Result<()>;
}

/// The Windows clipboard.
pub struct SystemClipboard;

impl Clipboard for SystemClipboard {
    fn get(&self, format: ClipFormat) -> io::Result<Option<Vec<u8>>> {
        files_win::clipboard_get(format)
    }

    fn set(&self, items: &[(ClipFormat, Vec<u8>)]) -> io::Result<()> {
        files_win::clipboard_set(items)
    }
}

/// What Ctrl+V would do.
#[derive(Debug)]
pub enum Pasting {
    /// Copy these in, or move them after a cut.
    Files {
        paths: Vec<PathBuf>,
        is_cut: bool,
    },
    /// Save this picture as a file.
    Picture(ClipPicture),
    Nothing,
}

/// A picture on the clipboard, as it was found there.
#[derive(Debug)]
pub enum ClipPicture {
    Png(Vec<u8>),
    /// CF_DIBV5 or CF_DIB.
    Dib(Vec<u8>),
}

const DROPEFFECT_COPY: u32 = 1;
const DROPEFFECT_MOVE: u32 = 2;
const DROPEFFECT_LINK: u32 = 4;
/// DROPFILES: where the names start, a point, whether it is in the non-client area,
/// whether the names are wide.
const DROPFILES_SIZE: u32 = 20;

/// Files copied (Ctrl+C) or cut (Ctrl+X), as Explorer puts them: CF_HDROP and a
/// "Preferred DropEffect" of move after a cut, copy or link otherwise.
pub fn copy_files(clipboard: &dyn Clipboard, paths: &[PathBuf], is_cut: bool) -> io::Result<()> {
    let effect = if is_cut {
        DROPEFFECT_MOVE
    } else {
        DROPEFFECT_COPY | DROPEFFECT_LINK
    };
    clipboard.set(&[
        (ClipFormat::Files, hdrop(paths)),
        (ClipFormat::DropEffect, effect.to_le_bytes().to_vec()),
    ])
}

/// Paths as text, one per line (Copy path, Copy folder path).
/// `text` as the clipboard's text, in place of what it held.
pub fn copy_text(clipboard: &dyn Clipboard, text: &str) -> io::Result<()> {
    let wide: Vec<u8> = text
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    clipboard.set(&[(ClipFormat::Text, wide)])
}

pub fn copy_paths(clipboard: &dyn Clipboard, paths: &[PathBuf]) -> io::Result<()> {
    let lines: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
    copy_text(clipboard, &lines.join("\r\n"))
}

/// The picture in the file at `path` (Copy the picture): a bitmap with transparency and
/// a PNG, which programs take as they prefer. Call it inside a COM apartment.
pub fn copy_picture(clipboard: &dyn Clipboard, path: &Path) -> io::Result<()> {
    let (dib, png) = files_win::picture_for_clipboard(path)?;
    clipboard.set(&[(ClipFormat::DibV5, dib), (ClipFormat::Png, png)])
}

/// What Ctrl+V would paste: files first, then a picture, a PNG before a bitmap.
pub fn what_to_paste(clipboard: &dyn Clipboard) -> io::Result<Pasting> {
    if let Some(bytes) = clipboard.get(ClipFormat::Files)? {
        let paths = hdrop_paths(&bytes);
        if !paths.is_empty() {
            let effect = clipboard
                .get(ClipFormat::DropEffect)?
                .and_then(|bytes| Some(u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?)));
            // A move only when the source said move and not copy: a program writing
            // "copy or move" gets a copy, so nothing leaves its place unasked.
            let is_cut =
                effect.is_some_and(|e| e & DROPEFFECT_MOVE != 0 && e & DROPEFFECT_COPY == 0);
            return Ok(Pasting::Files { paths, is_cut });
        }
    }
    if let Some(png) = clipboard.get(ClipFormat::Png)? {
        return Ok(Pasting::Picture(ClipPicture::Png(png)));
    }
    for format in [ClipFormat::DibV5, ClipFormat::Dib] {
        if let Some(dib) = clipboard.get(format)? {
            return Ok(Pasting::Picture(ClipPicture::Dib(dib)));
        }
    }
    Ok(Pasting::Nothing)
}

/// `pattern` with its date tokens filled from `at`: %Y (2026), %y (26), %m, %d, %H, %M,
/// %S (two digits each) and %% for a percent sign ("Pasted %Y-%m-%d %H-%M-%S").
pub fn pasted_name(pattern: &str, at: LocalTime) -> String {
    let mut name = String::new();
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            name.push(c);
            continue;
        }
        let _ = match chars.next() {
            Some('Y') => write!(name, "{:04}", at.year),
            Some('y') => write!(name, "{:02}", at.year % 100),
            Some('m') => write!(name, "{:02}", at.month),
            Some('d') => write!(name, "{:02}", at.day),
            Some('H') => write!(name, "{:02}", at.hour),
            Some('M') => write!(name, "{:02}", at.minute),
            Some('S') => write!(name, "{:02}", at.second),
            Some('%') => write!(name, "%"),
            Some(other) => write!(name, "%{other}"),
            None => write!(name, "%"),
        };
    }
    name
}

/// CF_HDROP for `paths`: a DROPFILES header with wide names, each ending in a NUL, the
/// list in another.
fn hdrop(paths: &[PathBuf]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for field in [DROPFILES_SIZE, 0, 0, 0, 1] {
        bytes.extend_from_slice(&field.to_le_bytes());
    }
    for path in paths {
        bytes.extend(
            path.as_os_str()
                .encode_wide()
                .chain([0])
                .flat_map(u16::to_le_bytes),
        );
    }
    bytes.extend_from_slice(&[0, 0]);
    bytes
}

/// The paths in a CF_HDROP; none when it is malformed.
fn hdrop_paths(bytes: &[u8]) -> Vec<PathBuf> {
    let word = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    let (Some(start), Some(wide)) = (word(0), word(16)) else {
        return Vec::new();
    };
    let names = bytes.get(start as usize..).unwrap_or_default();
    if wide != 0 {
        let units: Vec<u16> = names
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        units
            .split(|&u| u == 0)
            .take_while(|name| !name.is_empty())
            .map(|name| PathBuf::from(OsString::from_wide(name)))
            .collect()
    } else {
        // SIMPLIFICATION: an ANSI list, from an old program, is read as UTF-8, right for
        // ASCII names. Upgrade: MultiByteToWideChar with the ANSI code page.
        names
            .split(|&b| b == 0)
            .take_while(|name| !name.is_empty())
            .map(|name| PathBuf::from(String::from_utf8_lossy(name).into_owned()))
            .collect()
    }
}
#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::HashMap;

    use super::*;

    /// A clipboard in memory, as the system's would hold the same formats.
    #[derive(Default)]
    struct Memory(RefCell<HashMap<ClipFormat, Vec<u8>>>);

    impl Clipboard for Memory {
        fn get(&self, format: ClipFormat) -> io::Result<Option<Vec<u8>>> {
            Ok(self.0.borrow().get(&format).cloned())
        }

        fn set(&self, items: &[(ClipFormat, Vec<u8>)]) -> io::Result<()> {
            *self.0.borrow_mut() = items.iter().cloned().collect();
            Ok(())
        }
    }

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn copied_text_is_unicode_text_ending_in_a_nul() {
        let clipboard = Memory::default();
        copy_text(&clipboard, "é1").unwrap();
        let text = clipboard.get(ClipFormat::Text).unwrap().unwrap();
        assert_eq!(text, [0xE9, 0, b'1', 0, 0, 0]);
    }

    #[test]
    fn copied_files_paste_as_a_copy() {
        let clipboard = Memory::default();
        let copied = paths(&[r"C:\work\a.txt", r"C:\work\long name.pdf"]);
        copy_files(&clipboard, &copied, false).unwrap();
        match what_to_paste(&clipboard).unwrap() {
            Pasting::Files { paths, is_cut } => assert_eq!((paths, is_cut), (copied, false)),
            other => panic!("expected files, got {other:?}"),
        }
    }

    #[test]
    fn cut_then_paste_moves() {
        let clipboard = Memory::default();
        copy_files(&clipboard, &paths(&[r"C:\work\a.txt"]), true).unwrap();
        assert!(matches!(
            what_to_paste(&clipboard).unwrap(),
            Pasting::Files { is_cut: true, .. }
        ));
    }

    #[test]
    fn a_file_list_from_another_program_is_read() {
        // As Explorer writes CF_HDROP: a 20-byte DROPFILES header (wide names), each
        // name ending in a NUL, the list in another; its copy says "copy or link" (5).
        let mut hdrop = Vec::new();
        for field in [20u32, 7, 9, 0, 1] {
            hdrop.extend_from_slice(&field.to_le_bytes());
        }
        for name in [r"D:\x\é.txt", r"D:\y"] {
            hdrop.extend(name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        }
        hdrop.extend_from_slice(&[0, 0]);
        let clipboard = Memory::default();
        clipboard
            .set(&[
                (ClipFormat::Files, hdrop),
                (ClipFormat::DropEffect, 5u32.to_le_bytes().to_vec()),
            ])
            .unwrap();
        match what_to_paste(&clipboard).unwrap() {
            Pasting::Files { paths: got, is_cut } => {
                assert_eq!((got, is_cut), (paths(&[r"D:\x\é.txt", r"D:\y"]), false));
            }
            other => panic!("expected files, got {other:?}"),
        }
    }

    #[test]
    fn copy_path_puts_one_path_per_line() {
        let clipboard = Memory::default();
        copy_paths(&clipboard, &paths(&[r"C:\work\a.txt", r"C:\work\b"])).unwrap();
        let bytes = clipboard.get(ClipFormat::Text).unwrap().unwrap();
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        assert_eq!(
            String::from_utf16(&units).unwrap(),
            "C:\\work\\a.txt\r\nC:\\work\\b\0"
        );
    }

    #[test]
    fn a_picture_pastes_when_no_files_are_there_png_first() {
        let clipboard = Memory::default();
        assert!(matches!(
            what_to_paste(&clipboard).unwrap(),
            Pasting::Nothing
        ));
        clipboard.set(&[(ClipFormat::Dib, vec![1, 2, 3])]).unwrap();
        assert!(matches!(
            what_to_paste(&clipboard).unwrap(),
            Pasting::Picture(ClipPicture::Dib(_))
        ));
        clipboard
            .set(&[(ClipFormat::Dib, vec![1]), (ClipFormat::Png, vec![9])])
            .unwrap();
        match what_to_paste(&clipboard).unwrap() {
            Pasting::Picture(ClipPicture::Png(bytes)) => assert_eq!(bytes, [9]),
            other => panic!("expected the PNG, got {other:?}"),
        }
    }

    #[test]
    fn a_pasted_picture_is_named_by_its_date() {
        let at = LocalTime {
            year: 2026,
            month: 12,
            day: 24,
            hour: 10,
            minute: 30,
            second: 5,
        };
        assert_eq!(
            pasted_name("Pasted %Y-%m-%d %H-%M-%S", at),
            "Pasted 2026-12-24 10-30-05"
        );
        assert_eq!(pasted_name("%y%m%d %% done", at), "261224 % done");
    }
}
