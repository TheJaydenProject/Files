//! Taking a still in the helper (DESIGN FR-16): the screen under the pointer, the window
//! in front, or a region (picked over the frozen screens, or given), saved as a PNG under
//! the captures folder and put on the clipboard as CF_DIBV5 plus PNG.
//!
//! The parts that decide are tested where they live (still.rs, overlay.rs); this only
//! wires them to the screen, which no test may read (privacy: no test captures the
//! screen of the person running it).

use std::path::Path;

use files_media::Frame;
use files_win::{ClipFormat, OverlayEvent, OverlayKey, OverlayPicture, OverlayView};

use crate::messages::{CaptureDone, CaptureKind, CaptureRequest};
use crate::overlay::{
    PickerInput, PickerKey, PickerOutcome, Point, Rect, RegionPicker, region_on_screen,
};
use crate::record::{RecordTarget, region_at_pointer};
use crate::still::{compose, save_png};

/// Takes the still `request` asks for into `folder`: Done, None when a region picking
/// was cancelled, or why it failed.
pub fn take_still(request: &CaptureRequest, folder: &Path) -> Result<Option<CaptureDone>, String> {
    let (frame, region) = match (request.kind, request.region) {
        (CaptureKind::Screen, _) => (screen_under_pointer()?, None),
        (CaptureKind::Window, _) => {
            let window = files_win::foreground_window().ok_or("No window is in front.")?;
            (frame_of(files_win::grab_window(window, false))?, None)
        }
        (CaptureKind::Region, Some(given)) => {
            let region = region_given(given)?;
            (screens_in(region)?, Some(region))
        }
        (CaptureKind::Region, None) => {
            let desktop = rect_of(files_win::virtual_desktop());
            let frozen = screens_in(desktop)?;
            let Some(picked) = pick_region(&frozen, desktop)? else {
                return Ok(None);
            };
            let part = frozen.crop(
                i64::from(picked.x - desktop.x),
                i64::from(picked.y - desktop.y),
                u32::try_from(picked.width).unwrap_or(0),
                u32::try_from(picked.height).unwrap_or(0),
            );
            (part, Some(picked))
        }
        (CaptureKind::Mp4 | CaptureKind::Gif, _) => {
            return Err("A recording isn't a still.".into());
        }
    };
    if frame.width == 0 || frame.height == 0 {
        return Err("The capture came out empty.".into());
    }
    let png = files_media::encode_png(&frame).map_err(|e| e.to_string())?;
    let (path, bytes) = save_png(&png, folder, files_win::local_now())?;
    let clipboard = files_win::clipboard_set(&[
        (ClipFormat::DibV5, files_media::clipboard_bitmap(&frame)),
        (ClipFormat::Png, png),
    ]);
    Ok(Some(CaptureDone {
        path,
        kind: request.kind,
        bytes,
        region: region.map(|r| [r.x, r.y, r.width, r.height]),
        screens: crate::overlay::screens_now(),
        // Saved either way; the note says when the clipboard refused it.
        note: clipboard
            .err()
            .map(|e| format!("It isn't on the clipboard: {e}")),
    }))
}

/// The monitor under the pointer (the primary when it can't be told).
fn screen_under_pointer() -> Result<Frame, String> {
    let monitors = files_win::monitors().map_err(|e| e.to_string())?;
    let pointer = files_win::pointer_position();
    let under = monitors
        .iter()
        .find(|m| {
            pointer.is_some_and(|(x, y)| {
                x >= m.rect.left && x < m.rect.right && y >= m.rect.top && y < m.rect.bottom
            })
        })
        .or_else(|| monitors.iter().find(|m| m.primary))
        .ok_or("No monitor was found.")?;
    frame_of(files_win::grab_monitor(under.handle, false))
}

/// A region a request gives (the last region again), clipped to the monitors there are
/// now; why not, when it has no size or is on none of them (B-I4).
fn region_given(given: [i32; 4]) -> Result<Rect, String> {
    let monitors: Vec<[i32; 4]> = files_win::monitors()
        .map_err(|e| e.to_string())?
        .iter()
        .map(|m| {
            let r = rect_of(m.rect);
            [r.x, r.y, r.width, r.height]
        })
        .collect();
    let [x, y, width, height] =
        region_on_screen(given, &monitors).ok_or("The region has no size, or is on no monitor.")?;
    Ok(Rect {
        x,
        y,
        width,
        height,
    })
}

/// The part `region` of the screens, from a frame of each monitor it touches.
fn screens_in(region: Rect) -> Result<Frame, String> {
    let monitors = files_win::monitors().map_err(|e| e.to_string())?;
    let mut grabbed = Vec::new();
    for monitor in monitors {
        let place = rect_of(monitor.rect);
        if place.intersect(region).is_some() {
            grabbed.push((
                place,
                frame_of(files_win::grab_monitor(monitor.handle, false))?,
            ));
        }
    }
    if grabbed.is_empty() {
        return Err("The region is on no monitor.".into());
    }
    let screens: Vec<(Rect, &Frame)> = grabbed.iter().map(|(r, f)| (*r, f)).collect();
    Ok(compose(&screens, region))
}

/// What a recording takes: given (the last region again, or the size preset around the
/// pointer), or picked over the frozen screens; a click on a window with
/// `follow_window` follows that window. None when picking was cancelled.
pub fn pick_recording(
    request: &CaptureRequest,
    follow_window: bool,
) -> Result<Option<RecordTarget>, String> {
    if let Some(given) = request.region {
        return Ok(Some(RecordTarget::Region(region_given(given)?)));
    }
    if let Some([width, height]) = request.size {
        let monitors = files_win::monitors().map_err(|e| e.to_string())?;
        let (x, y) = files_win::pointer_position().unwrap_or_default();
        let pointer = Point { x, y };
        let monitor = monitors
            .iter()
            .map(|m| rect_of(m.rect))
            .find(|r| r.contains(pointer))
            .or_else(|| monitors.iter().find(|m| m.primary).map(|m| rect_of(m.rect)))
            .ok_or("No monitor was found.")?;
        return Ok(Some(RecordTarget::Region(region_at_pointer(
            (width, height),
            pointer,
            monitor,
        ))));
    }
    let desktop = rect_of(files_win::virtual_desktop());
    let frozen = screens_in(desktop)?;
    let windows = files_win::visible_windows();
    let Some(picked) = pick_region(&frozen, desktop)? else {
        return Ok(None);
    };
    // A click on a window picks exactly its rectangle: that window is followed.
    let clicked = windows.iter().find(|(_, r)| rect_of(*r) == picked);
    Ok(Some(match clicked {
        Some((hwnd, _)) if follow_window => RecordTarget::Window {
            hwnd: *hwnd,
            start: picked,
        },
        _ => RecordTarget::Region(picked),
    }))
}

/// Lets the person pick a region over `frozen` (all of `desktop`): None when cancelled.
fn pick_region(frozen: &Frame, desktop: Rect) -> Result<Option<Rect>, String> {
    let mut windows: Vec<Rect> = files_win::visible_windows()
        .into_iter()
        .map(|(_, r)| rect_of(r))
        .collect();
    // Empty desktop offers its monitor.
    windows.extend(
        files_win::monitors()
            .unwrap_or_default()
            .into_iter()
            .map(|m| rect_of(m.rect)),
    );
    let pointer = files_win::pointer_position().map_or(
        Point {
            x: desktop.x + desktop.width / 2,
            y: desktop.y + desktop.height / 2,
        },
        |(x, y)| Point { x, y },
    );
    let mut picker = RegionPicker::new(desktop, windows, pointer);
    let mut outcome: Option<Option<Rect>> = None;
    let first = view_of(&picker, false);
    let picture = OverlayPicture {
        area: win_rect_of(desktop),
        pixels: &frozen.pixels,
    };
    files_win::run_region_overlay(&picture, first, &mut |event| {
        match picker.input(input_of(event)) {
            PickerOutcome::Picked(r) => outcome = Some(Some(r)),
            PickerOutcome::Cancelled => outcome = Some(None),
            PickerOutcome::Picking => {}
        }
        view_of(&picker, outcome.is_some())
    })
    .map_err(|e| e.to_string())?;
    Ok(outcome.flatten())
}

fn view_of(picker: &RegionPicker, finished: bool) -> OverlayView {
    OverlayView {
        shown: picker.shown().map(win_rect_of),
        readout: picker.readout(),
        finished,
    }
}

fn input_of(event: OverlayEvent) -> PickerInput {
    match event {
        OverlayEvent::Move(x, y) => PickerInput::Move(Point { x, y }),
        OverlayEvent::Press(x, y) => PickerInput::Press(Point { x, y }),
        OverlayEvent::Release(x, y) => PickerInput::Release(Point { x, y }),
        OverlayEvent::Key { key, shift } => PickerInput::Key {
            key: match key {
                OverlayKey::Left => PickerKey::Left,
                OverlayKey::Right => PickerKey::Right,
                OverlayKey::Up => PickerKey::Up,
                OverlayKey::Down => PickerKey::Down,
                OverlayKey::Enter => PickerKey::Enter,
                OverlayKey::Escape => PickerKey::Escape,
            },
            shift,
        },
    }
}

fn frame_of(grabbed: std::io::Result<files_win::CapturedFrame>) -> Result<Frame, String> {
    let grabbed = grabbed.map_err(|e| format!("Windows gave no picture: {e}"))?;
    Frame::new(grabbed.width, grabbed.height, grabbed.pixels).map_err(|e| e.to_string())
}

fn rect_of(r: files_win::Rect) -> Rect {
    Rect {
        x: r.left,
        y: r.top,
        width: r.width(),
        height: r.height(),
    }
}

fn win_rect_of(r: Rect) -> files_win::Rect {
    files_win::Rect {
        left: r.x,
        top: r.y,
        right: r.x + r.width,
        bottom: r.y + r.height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // NFR-8's saving half on a synthetic 3840x2160 picture (no screen is captured, and the
    // clipboard isn't set, so whoever uses the PC keeps theirs): PNG encoding, the
    // clipboard's bitmap made, and the file saved. `cargo test -p files-capture --release
    // a_4k_snip -- --ignored --nocapture`; the numbers go in DESIGN 12.
    #[test]
    #[ignore]
    fn a_4k_snip_encodes_and_saves_in_time() {
        let (width, height) = (3840u32, 2160u32);
        // Screen-like: flat panels, with fine detail like text in some of them.
        let pixels: Vec<u8> = (0..width * height)
            .flat_map(|i| {
                let (x, y) = (i % width, i / width);
                let panel = ((x / 480) + (y / 270) * 8) as u8;
                if panel.is_multiple_of(3) && (x.is_multiple_of(7) || y.is_multiple_of(11)) {
                    [20, 20, 20, 255]
                } else {
                    [panel.wrapping_mul(29), 200 - panel, 120, 255]
                }
            })
            .collect();
        let frame = files_media::Frame::new(width, height, pixels).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let started = std::time::Instant::now();
        let png = files_media::encode_png(&frame).unwrap();
        let bitmap = files_media::clipboard_bitmap(&frame);
        let (path, bytes) =
            crate::still::save_png(&png, dir.path(), files_win::local_now()).unwrap();
        let took = started.elapsed();
        eprintln!(
            "3840x2160: PNG {:.1} MB, clipboard bitmap {:.1} MB, saved in {took:?}",
            bytes as f64 / 1_048_576.0,
            bitmap.len() as f64 / 1_048_576.0
        );
        assert!(path.exists());
        assert!(took.as_millis() <= 300, "{took:?}");
    }

    // NFR-8, for the owner on the reference PC: it captures the screen under the pointer,
    // so it never runs anywhere else. Run with `cargo test -p files-capture
    // whole_screen_snip -- --ignored` on a 3840x2160 screen; the snip goes to a temp folder.
    #[test]
    #[ignore]
    fn whole_screen_snip_under_300_ms() {
        let dir = tempfile::tempdir().unwrap();
        let request = CaptureRequest {
            kind: CaptureKind::Screen,
            region: None,
            delay_ms: 0,
            size: None,
        };
        let started = std::time::Instant::now();
        let done = take_still(&request, dir.path()).unwrap().unwrap();
        let took = started.elapsed();
        assert!(done.path.exists());
        assert!(took.as_millis() <= 300, "{took:?}");
    }
}
