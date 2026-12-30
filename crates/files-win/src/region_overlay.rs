//! The region picker's window (DESIGN Part II, Capture studio): the frozen screens over
//! every monitor, dimmed outside the rectangle being picked, with a crosshair at the
//! pointer, a magnifier beside it and the rectangle's size. It only draws and reports:
//! what an input means is decided by the caller (files-capture's RegionPicker).
//!
//! Never shown by a test: it covers every monitor. Drawn with GDI into a back buffer,
//! one blit a paint, so it can't flicker.
// SIMPLIFICATION: GDI, not Direct2D (DESIGN 6.7 names Direct2D): the frozen screens are
// memory bitmaps already, and GDI needs no device-loss handling. Its ceiling is a full
// repaint per pointer move, about 10 ms on two 1440p screens; past that, invalidate only
// what moved, or draw with Direct2D.

use std::ffi::c_void;
use std::io;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, BitBlt, COLORONCOLOR, CreateCompatibleDC,
    CreateDIBSection, CreateFontW, CreatePen, CreateSolidBrush, DIB_RGB_COLORS, DT_CENTER,
    DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, EndPaint, FW_SEMIBOLD, FillRect,
    HBITMAP, HDC, HGDIOBJ, InvalidateRect, LineTo, MoveToEx, PAINTSTRUCT, PS_SOLID, SRCCOPY,
    SelectObject, SetBkMode, SetStretchBltMode, SetTextColor, StretchBlt, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT,
    VK_SHIFT, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetMessageW,
    GetWindowLongPtrW, IDC_CROSS, IsWindow, LoadCursorW, MSG, RegisterClassExW, SW_SHOW,
    SetForegroundWindow, SetWindowLongPtrW, ShowWindow, TranslateMessage, WM_CLOSE, WM_DESTROY,
    WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_RBUTTONUP, WNDCLASSEXW,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::w;

use crate::window::Rect;

/// What happened over the picker, in physical pixels of the virtual desktop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayEvent {
    Move(i32, i32),
    Press(i32, i32),
    Release(i32, i32),
    Key { key: OverlayKey, shift: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayKey {
    Left,
    Right,
    Up,
    Down,
    Enter,
    Escape,
}

/// What to draw after an event, and whether picking has ended.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OverlayView {
    /// The rectangle offered or picked, in virtual-desktop pixels.
    pub shown: Option<Rect>,
    /// Its size, as shown beside it: "1920 × 1080".
    pub readout: String,
    pub finished: bool,
}

/// The frozen screens to pick over: BGRA, top row first, covering `area` (the virtual
/// desktop), `area`'s width and height in pixels.
pub struct OverlayPicture<'a> {
    pub area: Rect,
    pub pixels: &'a [u8],
}

/// How much of a pixel's brightness stays outside the rectangle.
const DIM: u32 = 115;
/// The magnifier: how many pixels it shows across, and how much bigger.
const LENS_PIXELS: i32 = 17;
const LENS_ZOOM: i32 = 8;
/// The accent the rectangle and the magnifier's edge are drawn in (0x00BBGGRR).
const ACCENT: COLORREF = COLORREF(0x00FF_C24C);

/// What the window procedure reaches while the picker runs.
struct Live<'a> {
    origin: (i32, i32),
    size: (i32, i32),
    bright: HDC,
    dark: HDC,
    back: HDC,
    view: OverlayView,
    pointer: (i32, i32),
    decide: &'a mut dyn FnMut(OverlayEvent) -> OverlayView,
}

/// A memory DC holding a DIB section of `pixels`, and what to free it with.
struct DibDc {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
}

impl DibDc {
    /// A `width` x `height` DIB section with `pixels` (BGRA, top row first) in it,
    /// selected into a memory DC; `dim` scales each colour by `dim`/256.
    fn new(width: i32, height: i32, pixels: &[u8], dim: Option<u32>) -> io::Result<DibDc> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // Negative: rows top first, as the pixels are.
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        // SAFETY (whole block): a DIB section of exactly `pixels`' size (checked by the
        // caller), filled through the pointer Windows hands back, then selected into a
        // DC of this thread; Drop undoes all three.
        unsafe {
            let bitmap = CreateDIBSection(
                None,
                &raw const info,
                DIB_RGB_COLORS,
                &raw mut bits,
                None,
                0,
            )?;
            if bits.is_null() {
                let _ = DeleteObject(HGDIOBJ(bitmap.0));
                return Err(io::Error::other("Windows made no bitmap for the picker"));
            }
            let target = std::slice::from_raw_parts_mut(bits.cast::<u8>(), pixels.len());
            match dim {
                None => target.copy_from_slice(pixels),
                Some(dim) => {
                    let (out_pixels, _) = target.as_chunks_mut::<4>();
                    let (in_pixels, _) = pixels.as_chunks::<4>();
                    for (out, pixel) in out_pixels.iter_mut().zip(in_pixels) {
                        for channel in 0..3 {
                            out[channel] = ((u32::from(pixel[channel]) * dim) >> 8) as u8;
                        }
                        out[3] = 255;
                    }
                }
            }
            let dc = CreateCompatibleDC(None);
            let old = SelectObject(dc, HGDIOBJ(bitmap.0));
            Ok(DibDc { dc, bitmap, old })
        }
    }
}

impl Drop for DibDc {
    fn drop(&mut self) {
        // SAFETY: the DC and bitmap made in `new`, freed once here.
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
        }
    }
}

/// Shows `picture` over every monitor, starting with `first`, and tells `decide` of each
/// pointer move, click and key until the view it returns says picking finished. Runs its
/// own messages on this thread, which must have no other window.
pub fn run_region_overlay(
    picture: &OverlayPicture<'_>,
    first: OverlayView,
    decide: &mut dyn FnMut(OverlayEvent) -> OverlayView,
) -> io::Result<()> {
    let (width, height) = (picture.area.width(), picture.area.height());
    let wanted = usize::try_from(width).unwrap_or(0) * usize::try_from(height).unwrap_or(0) * 4;
    if width <= 0 || height <= 0 || picture.pixels.len() != wanted {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "The frozen screens don't fill the picker.",
        ));
    }
    let bright = DibDc::new(width, height, picture.pixels, None)?;
    let dark = DibDc::new(width, height, picture.pixels, Some(DIM))?;
    // The back buffer every paint is put together in.
    let blank = vec![0u8; wanted];
    let back = DibDc::new(width, height, &blank, None)?;
    drop(blank);
    let class = w!("FilesRegionPicker");
    // SAFETY (whole block): a window class and window of this thread's own, destroyed
    // before this returns; GWLP_USERDATA points at `live` only while the loop runs.
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let window_class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(overlay_procedure),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_CROSS)?,
            lpszClassName: class,
            ..Default::default()
        };
        // Registering twice fails harmlessly: the class stays.
        RegisterClassExW(&raw const window_class);
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class,
            w!("Files: pick a region"),
            WS_POPUP,
            picture.area.left,
            picture.area.top,
            width,
            height,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        let mut live = Live {
            origin: (picture.area.left, picture.area.top),
            size: (width, height),
            bright: bright.dc,
            dark: dark.dc,
            back: back.dc,
            view: first,
            pointer: (picture.area.left + width / 2, picture.area.top + height / 2),
            decide,
        };
        if let Some((x, y)) = crate::capture::pointer_position() {
            live.pointer = (x, y);
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&raw mut live) as isize);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let mut message = MSG::default();
        // A window gone however it went (closing counts as Esc, but anything else that
        // destroys it too) ends the loop: no message would come to end it otherwise.
        while !live.view.finished
            && IsWindow(Some(hwnd)).as_bool()
            && GetMessageW(&raw mut message, None, 0, 0).as_bool()
        {
            let _ = TranslateMessage(&raw const message);
            DispatchMessageW(&raw const message);
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        let _ = ReleaseCapture();
        let _ = DestroyWindow(hwnd);
    }
    Ok(())
}

/// A client-area point in `lparam`, as virtual-desktop pixels.
fn point_of(live: &Live<'_>, lparam: LPARAM) -> (i32, i32) {
    let x = i32::from((lparam.0 & 0xFFFF) as u16 as i16);
    let y = i32::from(((lparam.0 >> 16) & 0xFFFF) as u16 as i16);
    (x + live.origin.0, y + live.origin.1)
}

/// What closing the picker counts as: Esc. Alt+F4 sends WM_CLOSE (after which Windows
/// would destroy the window), and a window destroyed another way sends WM_DESTROY.
fn close_event(message: u32) -> Option<OverlayEvent> {
    matches!(message, WM_CLOSE | WM_DESTROY).then_some(OverlayEvent::Key {
        key: OverlayKey::Escape,
        shift: false,
    })
}

unsafe extern "system" fn overlay_procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: GWLP_USERDATA is zero or points at the `Live` run_region_overlay keeps on
    // its stack while it dispatches, on this thread alone. SetCapture, ReleaseCapture,
    // BeginPaint and DefWindowProcW can send this procedure a message of their own: they
    // are called with no `&mut Live` alive, and each `&mut` below lasts one statement, so
    // a call made again from inside never makes a second one while the first is alive.
    unsafe {
        let live = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Live<'_>;
        if live.is_null() {
            return DefWindowProcW(hwnd, message, wparam, lparam);
        }
        match message {
            WM_LBUTTONDOWN => {
                let _ = SetCapture(hwnd);
            }
            WM_LBUTTONUP => {
                let _ = ReleaseCapture();
            }
            WM_PAINT => {
                paint(hwnd, &*live);
                return LRESULT(0);
            }
            _ => {}
        }
        let event = match message {
            WM_MOUSEMOVE => {
                let at = point_of(&*live, lparam);
                (*live).pointer = at;
                Some(OverlayEvent::Move(at.0, at.1))
            }
            WM_LBUTTONDOWN => {
                let at = point_of(&*live, lparam);
                Some(OverlayEvent::Press(at.0, at.1))
            }
            WM_LBUTTONUP => {
                let at = point_of(&*live, lparam);
                Some(OverlayEvent::Release(at.0, at.1))
            }
            // A right click cancels, as Esc does.
            WM_RBUTTONUP => Some(OverlayEvent::Key {
                key: OverlayKey::Escape,
                shift: false,
            }),
            WM_KEYDOWN => {
                let shift = GetKeyState(i32::from(VK_SHIFT.0)) < 0;
                let key = match wparam.0 as u16 {
                    k if k == VK_LEFT.0 => Some(OverlayKey::Left),
                    k if k == VK_RIGHT.0 => Some(OverlayKey::Right),
                    k if k == VK_UP.0 => Some(OverlayKey::Up),
                    k if k == VK_DOWN.0 => Some(OverlayKey::Down),
                    k if k == VK_RETURN.0 => Some(OverlayKey::Enter),
                    k if k == VK_ESCAPE.0 => Some(OverlayKey::Escape),
                    _ => None,
                };
                key.map(|key| OverlayEvent::Key { key, shift })
            }
            _ => close_event(message),
        };
        match event {
            Some(event) => {
                // `decide` is the caller's picker: plain Rust, it sends no message.
                let view = ((*live).decide)(event);
                (*live).view = view;
                let _ = InvalidateRect(Some(hwnd), None, false);
                LRESULT(0)
            }
            None => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}

/// Puts the picture together in the back buffer, then onto the window in one blit.
///
/// # Safety
/// `hwnd` is the picker's window and `live` its state, on the window's thread.
unsafe fn paint(hwnd: HWND, live: &Live<'_>) {
    // SAFETY: as the function's contract says; every GDI object made here is deleted
    // here, and the back buffer's DC belongs to `live`.
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let window_dc = BeginPaint(hwnd, &raw mut ps);
        let (width, height) = live.size;
        let back = live.back;
        let _ = BitBlt(back, 0, 0, width, height, Some(live.dark), 0, 0, SRCCOPY);
        let to_client = |x: i32, y: i32| (x - live.origin.0, y - live.origin.1);
        if let Some(shown) = live.view.shown {
            let (left, top) = to_client(shown.left, shown.top);
            let _ = BitBlt(
                back,
                left,
                top,
                shown.width(),
                shown.height(),
                Some(live.bright),
                left,
                top,
                SRCCOPY,
            );
            outline(back, left, top, shown.width(), shown.height());
            readout(
                hwnd,
                back,
                &live.view.readout,
                left,
                top,
                shown.height(),
                height,
            );
        }
        let (px, py) = to_client(live.pointer.0, live.pointer.1);
        crosshair(back, px, py, width, height);
        lens(back, live.bright, px, py, width, height);
        let _ = BitBlt(window_dc, 0, 0, width, height, Some(back), 0, 0, SRCCOPY);
        let _ = EndPaint(hwnd, &raw const ps);
    }
}

/// A two-pixel accent frame just inside the rectangle.
///
/// # Safety
/// `dc` is a live DC of this thread.
unsafe fn outline(dc: HDC, left: i32, top: i32, width: i32, height: i32) {
    // SAFETY: as the function's contract says; the brush is deleted here.
    unsafe {
        let brush = CreateSolidBrush(ACCENT);
        for edge in [
            RECT {
                left,
                top,
                right: left + width,
                bottom: top + 2,
            },
            RECT {
                left,
                top: top + height - 2,
                right: left + width,
                bottom: top + height,
            },
            RECT {
                left,
                top,
                right: left + 2,
                bottom: top + height,
            },
            RECT {
                left: left + width - 2,
                top,
                right: left + width,
                bottom: top + height,
            },
        ] {
            FillRect(dc, &raw const edge, brush);
        }
        let _ = DeleteObject(HGDIOBJ(brush.0));
    }
}

/// The size, in a dark box under the rectangle (above it when there is no room below).
///
/// # Safety
/// `hwnd` and `dc` are live and of this thread.
unsafe fn readout(
    hwnd: HWND,
    dc: HDC,
    text: &str,
    left: i32,
    top: i32,
    rect_height: i32,
    height: i32,
) {
    if text.is_empty() {
        return;
    }
    // SAFETY: as the function's contract says; the font and brush are deleted here.
    unsafe {
        let scale = GetDpiForWindow(hwnd).max(96) as i32;
        let box_height = 28 * scale / 96;
        let box_width = 140 * scale / 96;
        let below = top + rect_height + 6;
        let y = if below + box_height <= height {
            below
        } else {
            (top - box_height - 6).max(0)
        };
        let mut area = RECT {
            left,
            top: y,
            right: left + box_width,
            bottom: y + box_height,
        };
        let brush = CreateSolidBrush(COLORREF(0x0020_2020));
        FillRect(dc, &raw const area, brush);
        let _ = DeleteObject(HGDIOBJ(brush.0));
        let font = CreateFontW(
            -(16 * scale / 96),
            0,
            0,
            0,
            FW_SEMIBOLD.0 as i32,
            0,
            0,
            0,
            Default::default(),
            Default::default(),
            Default::default(),
            Default::default(),
            0,
            w!("Segoe UI"),
        );
        let old = SelectObject(dc, HGDIOBJ(font.0));
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(0x00FF_FFFF));
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        DrawTextW(
            dc,
            &mut wide,
            &raw mut area,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        SelectObject(dc, old);
        let _ = DeleteObject(HGDIOBJ(font.0));
    }
}

/// Two thin lines through the pointer, across the whole picker.
///
/// # Safety
/// `dc` is a live DC of this thread.
unsafe fn crosshair(dc: HDC, x: i32, y: i32, width: i32, height: i32) {
    // SAFETY: as the function's contract says; the pen is deleted here.
    unsafe {
        let pen = CreatePen(PS_SOLID, 1, COLORREF(0x00E0_E0E0));
        let old = SelectObject(dc, HGDIOBJ(pen.0));
        let _ = MoveToEx(dc, 0, y, None);
        let _ = LineTo(dc, width, y);
        let _ = MoveToEx(dc, x, 0, None);
        let _ = LineTo(dc, x, height);
        SelectObject(dc, old);
        let _ = DeleteObject(HGDIOBJ(pen.0));
    }
}

/// The magnifier: the pixels around the pointer, `LENS_ZOOM` times bigger, beside it
/// (on the other side near an edge), with the pixel under the pointer framed.
///
/// # Safety
/// `dc` and `bright` are live DCs of this thread.
unsafe fn lens(dc: HDC, bright: HDC, x: i32, y: i32, width: i32, height: i32) {
    let side = LENS_PIXELS * LENS_ZOOM;
    let gap = 24;
    let left = if x + gap + side <= width {
        x + gap
    } else {
        x - gap - side
    };
    let top = if y + gap + side <= height {
        y + gap
    } else {
        y - gap - side
    };
    // SAFETY: as the function's contract says; the brush is deleted here.
    unsafe {
        SetStretchBltMode(dc, COLORONCOLOR);
        let half = LENS_PIXELS / 2;
        let _ = StretchBlt(
            dc,
            left,
            top,
            side,
            side,
            Some(bright),
            x - half,
            y - half,
            LENS_PIXELS,
            LENS_PIXELS,
            SRCCOPY,
        );
        outline(dc, left - 2, top - 2, side + 4, side + 4);
        let brush = CreateSolidBrush(COLORREF(0x00FF_FFFF));
        let middle = left + half * LENS_ZOOM;
        let centre = top + half * LENS_ZOOM;
        for edge in [
            RECT {
                left: middle,
                top: centre,
                right: middle + LENS_ZOOM,
                bottom: centre + 1,
            },
            RECT {
                left: middle,
                top: centre + LENS_ZOOM - 1,
                right: middle + LENS_ZOOM,
                bottom: centre + LENS_ZOOM,
            },
            RECT {
                left: middle,
                top: centre,
                right: middle + 1,
                bottom: centre + LENS_ZOOM,
            },
            RECT {
                left: middle + LENS_ZOOM - 1,
                top: centre,
                right: middle + LENS_ZOOM,
                bottom: centre + LENS_ZOOM,
            },
        ] {
            FillRect(dc, &raw const edge, brush);
        }
        let _ = DeleteObject(HGDIOBJ(brush.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_the_picker_any_way_cancels_it() {
        // Alt+F4 sends WM_CLOSE, and Windows would destroy the window, leaving the loop
        // waiting for ever and every later capture dropped (A-3): closing is Esc. The
        // window itself is never shown by a test (privacy rule 3).
        let cancel = Some(OverlayEvent::Key {
            key: OverlayKey::Escape,
            shift: false,
        });
        assert_eq!(close_event(WM_CLOSE), cancel);
        assert_eq!(close_event(WM_DESTROY), cancel);
        assert_eq!(close_event(WM_MOUSEMOVE), None);
    }
}
