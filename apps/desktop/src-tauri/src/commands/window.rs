//! The custom titlebar's commands (DESIGN Part II, "Panes, tabs, views"). They go
//! through Files' own commands rather than Tauri's window API, so the window keeps
//! only the permission to listen for events.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use files_core::{ErrorCode, IpcError};
use files_settings::WindowGeometry;
use files_win::{ButtonState, MaxButtonSink, Rect};
use serde::{Deserialize, Serialize};
use tauri_specta::Event;

use crate::AppState;
use crate::commands::layout::{LayoutDto, WindowLayoutDto};

/// Sent to a window when it is maximized or restored, so its titlebar shows the right
/// button.
#[derive(Debug, Clone, Serialize, specta::Type, tauri_specta::Event)]
pub struct WindowStateChanged {
    pub maximized: bool,
}

/// Tells `window` whether it is maximized now.
pub fn announce_state(window: &tauri::Window) {
    let changed = WindowStateChanged {
        maximized: window.is_maximized().unwrap_or(false),
    };
    if let Err(e) = changed.emit_to(window, window.label()) {
        tracing::warn!(error = %e, "couldn't tell the titlebar the window's state");
    }
}

fn failed(error: tauri::Error) -> IpcError {
    IpcError::new(ErrorCode::Internal, "Windows didn't do that to the window.")
        .with_detail(error.to_string())
}

// Not async: these run on the window's own thread, where Windows wants window changes,
// and a drag must start while the mouse button is still down.

#[tauri::command]
pub fn window_is_maximized(window: tauri::Window) -> Result<bool, IpcError> {
    window.is_maximized().map_err(failed)
}

#[tauri::command]
pub fn window_minimize(window: tauri::Window) -> Result<(), IpcError> {
    window.minimize().map_err(failed)
}

#[tauri::command]
pub fn window_toggle_maximize(window: tauri::Window) -> Result<(), IpcError> {
    if window.is_maximized().map_err(failed)? {
        window.unmaximize().map_err(failed)
    } else {
        window.maximize().map_err(failed)
    }
}

#[tauri::command]
pub fn window_close(window: tauri::Window) -> Result<(), IpcError> {
    window.close().map_err(failed)
}

/// The viewer's Full screen, on or off; whether it's full screen now.
#[tauri::command]
pub fn window_toggle_full_screen(window: tauri::Window) -> Result<bool, IpcError> {
    let is_full = window.is_fullscreen().map_err(failed)?;
    window.set_fullscreen(!is_full).map_err(failed)?;
    Ok(!is_full)
}

/// Starts moving the window with the mouse, as a press on a native titlebar does.
/// Dragging it to a screen edge snaps it there.
#[tauri::command]
pub fn window_start_drag(window: tauri::Window) -> Result<(), IpcError> {
    window.start_dragging().map_err(failed)
}

/// Opens the window menu (Restore, Move, Size, Minimize, Maximize, Close) under the
/// mouse, as a right-click on a native titlebar does (final review M-19).
#[tauri::command]
pub fn window_show_menu(window: tauri::Window) -> Result<(), IpcError> {
    let hwnd = window.hwnd().map_err(failed)?.0 as isize;
    files_win::show_window_menu(hwnd).map_err(|e| {
        IpcError::new(ErrorCode::Internal, "The window menu didn't open.")
            .with_detail(e.to_string())
    })
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct WindowNewRequest {
    /// The new window's one window tab: a pane tab torn off sits in its left pane, a
    /// window tab torn off comes whole.
    pub layout: LayoutDto,
    /// Where the tab was dropped, in physical screen pixels; the window opens under it.
    pub x: Option<i32>,
    pub y: Option<i32>,
}

/// Where the pointer sits in a torn-off window: over its titlebar, near the left.
const GRAB: (i32, i32) = (120, 16);

/// Where a new window opens: under the pointer where a tab was `dropped` (physical
/// pixels), `size` big; else down and right of the window that asked, on its monitor,
/// as the tray's New window cascades from the front one; None when that window can't
/// say where it is (minimized), and Windows places it.
pub fn new_window_place(
    dropped: Option<(i32, i32)>,
    size: (u32, u32),
    asking: Option<&WindowGeometry>,
) -> Option<WindowGeometry> {
    match dropped {
        Some((x, y)) => Some(WindowGeometry {
            x: x - GRAB.0,
            y: y - GRAB.1,
            w: size.0,
            h: size.1,
            monitor: String::new(),
            maximized: false,
        }),
        None => asking.map(crate::window::cascade_from),
    }
}

/// Opens a new window with one window tab: a tab torn off its strip, or "Open the tab
/// in a new window" (DESIGN B-13). Async: building a window from the main thread's own
/// command could deadlock.
#[tauri::command(async)]
pub fn window_new_with_tab(
    app: tauri::AppHandle,
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: WindowNewRequest,
) -> Result<(), IpcError> {
    let size = window.inner_size().map_err(failed)?;
    let asking = crate::window::geometry_of(&window);
    let place = new_window_place(
        request.x.zip(request.y),
        (size.width, size.height),
        asking.as_ref(),
    );
    let layout = WindowLayoutDto {
        tabs: vec![request.layout],
        active: 0,
    };
    let label = state.windows.open(layout, place.clone());
    crate::window::build_window(&app, &label, &state.settings.config().look, place.as_ref())
        .map_err(|e| {
            state.windows.forget(&label);
            IpcError::new(ErrorCode::Internal, "The new window didn't open.")
                .with_detail(e.to_string())
        })
}

/// Where the page's maximize button is, in CSS pixels from the top left of the page.
#[derive(Debug, Clone, Copy, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct MaxButtonPlaceRequest {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// How the page should draw its maximize button while Windows owns the mouse there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum MaxButtonLook {
    Normal,
    Hovered,
    Pressed,
}

#[derive(Debug, Clone, Serialize, specta::Type, tauri_specta::Event)]
pub struct WindowButtonState {
    pub look: MaxButtonLook,
}

/// Each window's Snap Layouts window and where its button was last reported.
#[derive(Default)]
pub struct MaxButtons {
    placed: Mutex<HashMap<String, (MaxButtonSink, MaxButtonPlaceRequest)>>,
}

impl MaxButtons {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, (MaxButtonSink, MaxButtonPlaceRequest)>> {
        self.placed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Puts a window's sink back over its button after the window's scale changed;
    /// `scale` is physical pixels per CSS pixel (`sink_scale`).
    pub fn rescale(&self, window: &tauri::Window, scale: f64) {
        if let Some((sink, css)) = self.lock().get(window.label()) {
            sink.place(physical(*css, scale));
        }
    }

    /// Windows destroys the sink with its window; this forgets it.
    pub fn forget(&self, window: &str) {
        self.lock().remove(window);
    }
}

/// Physical pixels per CSS pixel: the monitor's scale times the window zoom (look.scale),
/// which the webview applies to the page as well.
pub fn sink_scale(scale_factor: f64, look_scale: f64) -> f64 {
    scale_factor * crate::window::window_zoom(look_scale)
}

fn physical(css: MaxButtonPlaceRequest, scale: f64) -> Rect {
    let px = |v: f64| (v * scale).round() as i32;
    Rect {
        left: px(css.x),
        top: px(css.y),
        right: px(css.x + css.width),
        bottom: px(css.y + css.height),
    }
}

/// Covers the page's maximize button with the window that makes Windows 11 show Snap
/// Layouts there (files-win's caption.rs), creating it the first time. Not async: it
/// must run on the window's own thread.
#[tauri::command]
pub fn window_place_max_button(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: MaxButtonPlaceRequest,
) -> Result<(), IpcError> {
    let scale = sink_scale(
        window.scale_factor().map_err(failed)?,
        state.settings.config().look.scale,
    );
    let mut placed = state.max_buttons.lock();
    let sink = match placed.get(window.label()) {
        Some((sink, _)) => *sink,
        None => {
            let hwnd = window.hwnd().map_err(failed)?.0 as isize;
            let target = window.clone();
            let (sink, kind) = MaxButtonSink::create(hwnd, move |s| announce_button(&target, s))?;
            tracing::info!(?kind, window = window.label(), "Snap Layouts window made");
            sink
        }
    };
    sink.place(physical(request, scale));
    placed.insert(window.label().to_owned(), (sink, request));
    Ok(())
}

fn announce_button(window: &tauri::Window, state: ButtonState) {
    let look = match state {
        ButtonState::Normal => MaxButtonLook::Normal,
        ButtonState::Hovered => MaxButtonLook::Hovered,
        ButtonState::Pressed => MaxButtonLook::Pressed,
    };
    if let Err(e) = (WindowButtonState { look }).emit_to(window, window.label()) {
        tracing::warn!(error = %e, "couldn't tell the titlebar how to draw its button");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_button_scales_to_physical_pixels() {
        let css = MaxButtonPlaceRequest {
            x: 1308.0,
            y: 0.0,
            width: 46.0,
            height: 40.0,
        };
        let r = physical(css, 1.5);
        assert_eq!((r.left, r.top, r.right, r.bottom), (1962, 0, 2031, 60));
    }

    /// Final review I-2: window zoom (look.scale) scales CSS pixels too, so a page's
    /// button at 125% sits a quarter further out than the monitor's scale alone says.
    #[test]
    fn the_button_scales_with_the_window_zoom_too() {
        let css = MaxButtonPlaceRequest {
            x: 1000.0,
            y: 0.0,
            width: 46.0,
            height: 40.0,
        };
        let r = physical(css, sink_scale(1.5, 1.25));
        assert_eq!((r.left, r.top, r.right, r.bottom), (1875, 0, 1961, 75));
        assert_eq!(sink_scale(1.0, f64::NAN), 1.0, "a broken scale is no zoom");
    }

    #[test]
    fn a_new_window_cascades_from_the_window_that_asked() {
        // On the second monitor, above the primary one, as the owner's checks run.
        let asking = WindowGeometry {
            x: 160,
            y: -1040,
            w: 1400,
            h: 900,
            monitor: r"\\.\DISPLAY2".into(),
            maximized: false,
        };
        // The menu's New window: down and right of the window that asked, on its monitor
        // (follow-up 5: it opened where Windows put it, the primary monitor).
        let place = new_window_place(None, (1400, 900), Some(&asking)).unwrap();
        assert_eq!((place.x, place.y), (192, -1008));
        assert_eq!(place.monitor, asking.monitor);
        assert!(!place.maximized);
        // A maximized window's cascade opens restored, beside it.
        let maximized = WindowGeometry {
            maximized: true,
            ..asking.clone()
        };
        assert!(
            !new_window_place(None, (1400, 900), Some(&maximized))
                .unwrap()
                .maximized
        );
        // A tab torn off and dropped opens under the pointer, as before.
        let dropped = new_window_place(Some((900, -500)), (1200, 800), Some(&asking)).unwrap();
        assert_eq!(
            (dropped.x, dropped.y, dropped.w, dropped.h),
            (780, -516, 1200, 800)
        );
        // A window that can't say where it is (minimized): Windows places the new one.
        assert_eq!(new_window_place(None, (1400, 900), None), None);
    }
}
