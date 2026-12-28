//! The Windows clipboard: formats in, formats out. What they mean is files-shell's.

use std::io;
use std::sync::OnceLock;
use std::thread;
use std::time::Duration;

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE,
};
use windows::core::{PCWSTR, w};

/// The formats Files reads and writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClipFormat {
    /// CF_HDROP: a DROPFILES list of paths.
    Files,
    /// "Preferred DropEffect": a DWORD, DROPEFFECT_MOVE after a cut.
    DropEffect,
    /// CF_UNICODETEXT: UTF-16 text ending in a NUL.
    Text,
    /// CF_DIB: a BITMAPINFO header and pixels.
    Dib,
    /// CF_DIBV5: the same with a BITMAPV5HEADER.
    DibV5,
    /// "PNG": a PNG file's bytes, as browsers and the Snipping Tool put them.
    Png,
}

const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;
const CF_DIBV5: u32 = 17;

fn id_of(format: ClipFormat) -> u32 {
    static DROP_EFFECT: OnceLock<u32> = OnceLock::new();
    static PNG: OnceLock<u32> = OnceLock::new();
    match format {
        ClipFormat::Files => CF_HDROP,
        ClipFormat::Text => CF_UNICODETEXT,
        ClipFormat::Dib => CF_DIB,
        ClipFormat::DibV5 => CF_DIBV5,
        // SAFETY: constant NUL-terminated names; registering one returns the same id
        // every time.
        ClipFormat::DropEffect => *DROP_EFFECT
            .get_or_init(|| unsafe { RegisterClipboardFormatW(w!("Preferred DropEffect")) }),
        ClipFormat::Png => *PNG.get_or_init(|| unsafe { RegisterClipboardFormatW(w!("PNG")) }),
    }
}

/// Whether the clipboard holds `format`, without opening it.
pub fn clipboard_has(format: ClipFormat) -> bool {
    // SAFETY: only asks about a format id.
    unsafe { IsClipboardFormatAvailable(id_of(format)) }.is_ok()
}

/// The clipboard's data in `format`; None when it holds no such format.
pub fn clipboard_get(format: ClipFormat) -> io::Result<Option<Vec<u8>>> {
    if !clipboard_has(format) {
        return Ok(None);
    }
    let _open = Open::new(None)?;
    // SAFETY: the clipboard is open on this thread; the handle is the clipboard's, valid
    // until it closes, and is read only between GlobalLock and GlobalUnlock, within the
    // size GlobalSize gives.
    unsafe {
        let Ok(handle) = GetClipboardData(id_of(format)) else {
            return Ok(None);
        };
        let memory = HGLOBAL(handle.0);
        let size = GlobalSize(memory);
        let data = GlobalLock(memory);
        if data.is_null() {
            return Err(io::Error::last_os_error());
        }
        let bytes = std::slice::from_raw_parts(data.cast::<u8>(), size).to_vec();
        let _ = GlobalUnlock(memory);
        Ok(Some(bytes))
    }
}

/// Puts `items` on the clipboard in place of what it held; no items empties it.
pub fn clipboard_set(items: &[(ClipFormat, Vec<u8>)]) -> io::Result<()> {
    let owner = Owner::new()?;
    let _open = Open::new(Some(owner.0))?;
    // SAFETY: the clipboard is open on this thread, owned by `owner`, as SetClipboardData
    // needs after EmptyClipboard.
    unsafe { EmptyClipboard() }?;
    for (format, bytes) in items {
        let memory = global_copy(bytes)?;
        // SAFETY: `memory` is a movable global block holding `bytes`. On success the
        // clipboard owns it; on failure it is still ours, and freed here.
        if let Err(e) = unsafe { SetClipboardData(id_of(*format), Some(HANDLE(memory.0))) } {
            let _ = unsafe { GlobalFree(Some(memory)) };
            return Err(e.into());
        }
    }
    Ok(())
}

/// A movable global block holding `bytes`, as the clipboard takes data.
pub(crate) fn global_copy(bytes: &[u8]) -> io::Result<HGLOBAL> {
    // SAFETY: allocates at least one byte (a zero-size block can't be locked) and copies
    // `bytes` into it while it is locked.
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1))?;
        let data = GlobalLock(memory);
        if data.is_null() {
            let e = io::Error::last_os_error();
            let _ = GlobalFree(Some(memory));
            return Err(e);
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), data.cast::<u8>(), bytes.len());
        let _ = GlobalUnlock(memory);
        Ok(memory)
    }
}

/// The clipboard, open on this thread until dropped.
struct Open;

impl Open {
    /// Opens the clipboard, waiting up to 200 ms while another program has it open.
    fn new(owner: Option<HWND>) -> io::Result<Open> {
        let mut failure = None;
        for _ in 0..20 {
            // SAFETY: `owner` is None or a window this thread made; Drop closes it.
            match unsafe { OpenClipboard(owner) } {
                Ok(()) => return Ok(Open),
                Err(e) => failure = Some(e),
            }
            thread::sleep(Duration::from_millis(10));
        }
        let why = failure.map(|e| e.message()).unwrap_or_default();
        Err(io::Error::other(format!(
            "Another program is using the clipboard. {why}"
        )))
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: this thread opened the clipboard in `new`.
        let _ = unsafe { CloseClipboard() };
    }
}

/// A message-only window owning the clipboard while Files writes to it: after
/// EmptyClipboard, SetClipboardData fails on a clipboard opened without an owner. The
/// data stays on the clipboard once the window is gone.
struct Owner(HWND);

impl Owner {
    fn new() -> io::Result<Owner> {
        // SAFETY: the system's STATIC class as a message-only window (HWND_MESSAGE), on
        // this thread, destroyed in Drop.
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                PCWSTR::null(),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
        }?;
        Ok(Owner(hwnd))
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        // SAFETY: this thread made the window in `new`.
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Ignored: it replaces whatever the person running the tests has on the clipboard.
    // Run it by hand with `cargo test -p files-win clipboard -- --ignored`.
    #[test]
    #[ignore]
    fn the_system_clipboard_keeps_what_is_put_on_it() {
        let text: Vec<u8> = "C:\\a.txt\0"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let effect = 2u32.to_le_bytes().to_vec();
        clipboard_set(&[
            (ClipFormat::Text, text.clone()),
            (ClipFormat::DropEffect, effect.clone()),
        ])
        .unwrap();
        assert!(clipboard_has(ClipFormat::Text));
        let got = clipboard_get(ClipFormat::Text).unwrap().unwrap();
        assert_eq!(got[..text.len()], text[..]);
        let got = clipboard_get(ClipFormat::DropEffect).unwrap().unwrap();
        assert_eq!(got[..4], effect[..]);
        assert_eq!(clipboard_get(ClipFormat::Files).unwrap(), None);
        clipboard_set(&[]).unwrap();
        assert!(!clipboard_has(ClipFormat::Text), "no items empties it");
    }
}
