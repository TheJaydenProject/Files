//! Drag and drop for the window (DESIGN Part II, B-14): files dropped from Explorer and
//! other programs onto a pane or a folder row, and rows dragged out with Windows' drag
//! image.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Mutex, MutexGuard, PoisonError};

use files_core::{ErrorCode, IpcError};
use files_jobs::{Created, UndoStep};
use files_win::{DragKeys, DropEffect, DropHandler, DropRegistration, Effects};
use serde::{Deserialize, Serialize};
use tauri::Manager;
use tauri_specta::Event;

use crate::AppState;
use crate::commands::ops::{
    ItemsRequest, OTHER_PROGRAMS_GET_ANOTHER, full_path, record_now, refuse_unreachable, resolve,
};

/// A pane's list in the window's client pixels: a drop there lands in its folder, or in
/// the folder row under the point.
#[derive(Debug, Clone, Deserialize, specta::Type)]
pub struct DropZone {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub folder: String,
}

impl DropZone {
    fn contains(&self, (x, y): (i32, i32)) -> bool {
        let (x, y) = (f64::from(x), f64::from(y));
        (self.left..self.right).contains(&x) && (self.top..self.bottom).contains(&y)
    }
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct DropZonesRequest {
    pub zones: Vec<DropZone>,
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct ShortcutsRequest {
    pub paths: Vec<String>,
    pub folder: String,
}

/// What a drop does in the page.
#[derive(Debug, Clone, Copy, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum DroppedAs {
    Copy,
    Move,
    /// "Create shortcuts here".
    Link,
}

/// A drag of files over the window, told to its page.
#[derive(Debug, Clone, Serialize, specta::Type, tauri_specta::Event)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DragOverWindow {
    /// Files came over the window: the page says where its panes are (drop_zones_set).
    Entered,
    /// The drag is at this point, in client pixels: the page marks the folder row there.
    Moved {
        x: i32,
        y: i32,
    },
    Left,
    /// Dropped at this point: the page puts them in the folder row or pane there.
    Dropped {
        paths: Vec<String>,
        x: i32,
        y: i32,
        effect: DroppedAs,
    },
}

/// Where the page's panes are, for the drag over the window now.
#[tauri::command]
pub fn drop_zones_set(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: DropZonesRequest,
) -> Result<(), IpcError> {
    lock(&state.drop_zones).insert(window.label().to_owned(), request.zones);
    Ok(())
}

/// Drags the selection out with Windows' drag image. The drag runs on the window's thread
/// until the drop; the page calls this while the mouse button is still down.
#[tauri::command(async)]
pub fn drag_start(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: ItemsRequest,
) -> Result<(), IpcError> {
    let paths = resolve(request.items, &window, &state)?;
    // The program it's dropped on reads plain paths, which reach the file beside such a name.
    refuse_unreachable(&paths, OTHER_PROGRAMS_GET_ANOTHER)?;
    let hwnd = window.hwnd().map_err(window_error)?.0 as isize;
    window
        .run_on_main_thread(move || {
            // The target does the work: after a move Explorer has moved them itself, so
            // Files deletes nothing here.
            if let Err(e) = files_win::drag_out(hwnd, &paths) {
                tracing::warn!(error = %e, "the drag didn't start");
            }
        })
        .map_err(window_error)
}

/// "Create shortcuts here" (an Alt drop): a shortcut in `folder` to each path; their
/// names. Ctrl+Z takes them back.
#[tauri::command(async)]
pub fn ops_shortcuts(
    state: tauri::State<'_, AppState>,
    request: ShortcutsRequest,
) -> Result<Vec<String>, IpcError> {
    let folder = full_path(&request.folder)?;
    let targets = request
        .paths
        .iter()
        .map(|p| full_path(p))
        .collect::<Result<Vec<_>, _>>()?;
    let made = files_shell::create_shortcuts(&targets, &folder)?;
    let names: Vec<String> = made
        .iter()
        .filter_map(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .collect();
    let created: Vec<Created> = made.iter().filter_map(|p| Created::of(p).ok()).collect();
    if let Some(first) = names.first()
        && !created.is_empty()
    {
        record_now(
            &state.journal,
            "make shortcuts",
            UndoStep::Copy { created },
            first,
        );
    }
    Ok(names)
}

/// What a drop of `paths` at `at` does: the default in the folder of the pane there
/// (Explorer's rules), nothing outside every pane or before the page has said where they
/// are.
fn effect_in(
    zones: &[DropZone],
    paths: &[PathBuf],
    at: (i32, i32),
    keys: DragKeys,
    allowed: Effects,
) -> DropEffect {
    match zones.iter().find(|zone| zone.contains(at)) {
        Some(zone) => files_shell::default_effect(paths, Path::new(&zone.folder), keys, allowed),
        None => DropEffect::None,
    }
}

/// What the source is told a drop did. A move is Files' own job: told "copy", the source
/// never deletes what the job is still moving.
fn reported(effect: DropEffect) -> DropEffect {
    match effect {
        DropEffect::Move => DropEffect::Copy,
        other => other,
    }
}

/// A window's drops, on the main thread, which OLE calls it on.
struct WindowDrop {
    window: tauri::WebviewWindow,
    paths: RefCell<Vec<PathBuf>>,
    last: Cell<Option<(i32, i32)>>,
}

impl WindowDrop {
    fn tell(&self, event: DragOverWindow) {
        if let Err(e) = event.emit_to(&self.window, self.window.label()) {
            tracing::warn!(error = %e, "couldn't tell the page about a drag");
        }
    }

    fn effect_at(&self, at: (i32, i32), keys: DragKeys, allowed: Effects) -> DropEffect {
        let state = self.window.state::<AppState>();
        let zones = lock(&state.drop_zones);
        let zones = zones
            .get(self.window.label())
            .map_or(&[][..], Vec::as_slice);
        effect_in(zones, &self.paths.borrow(), at, keys, allowed)
    }
}

impl DropHandler for WindowDrop {
    fn enter(
        &self,
        paths: &[PathBuf],
        at: (i32, i32),
        keys: DragKeys,
        allowed: Effects,
    ) -> DropEffect {
        paths.clone_into(&mut self.paths.borrow_mut());
        // An earlier drag's zones may be out of date: the page sends new ones.
        lock(&self.window.state::<AppState>().drop_zones).remove(self.window.label());
        self.tell(DragOverWindow::Entered);
        self.effect_at(at, keys, allowed)
    }

    fn over(&self, at: (i32, i32), keys: DragKeys, allowed: Effects) -> DropEffect {
        if self.last.replace(Some(at)) != Some(at) {
            self.tell(DragOverWindow::Moved { x: at.0, y: at.1 });
        }
        self.effect_at(at, keys, allowed)
    }

    fn leave(&self) {
        self.paths.take();
        self.last.set(None);
        self.tell(DragOverWindow::Left);
    }

    fn dropped(
        &self,
        paths: Vec<PathBuf>,
        at: (i32, i32),
        keys: DragKeys,
        allowed: Effects,
    ) -> DropEffect {
        self.last.set(None);
        *self.paths.borrow_mut() = paths;
        let effect = self.effect_at(at, keys, allowed);
        let paths = self.paths.take();
        let what = match effect {
            DropEffect::Copy => DroppedAs::Copy,
            DropEffect::Move => DroppedAs::Move,
            DropEffect::Link => DroppedAs::Link,
            DropEffect::None => {
                self.tell(DragOverWindow::Left);
                return DropEffect::None;
            }
        };
        self.tell(DragOverWindow::Dropped {
            paths: paths.iter().map(|p| p.display().to_string()).collect(),
            x: at.0,
            y: at.1,
            effect: what,
        });
        reported(effect)
    }
}

thread_local! {
    /// Each window's drop targets, kept on the main thread, which OLE calls them on.
    static TARGETS: RefCell<HashMap<String, DropRegistration>> = RefCell::new(HashMap::new());
}

/// Makes `window` take drops: its page's own drop handling (WebView2's) gives way to
/// Files'. Runs on the main thread once the window and its webview exist.
pub fn take_drops(window: &tauri::WebviewWindow) {
    let target = window.clone();
    let queued = window.run_on_main_thread(move || {
        let hwnd = match target.hwnd() {
            Ok(hwnd) => hwnd.0 as isize,
            Err(e) => {
                tracing::warn!(error = %e, "the window takes no drops: it has no handle");
                return;
            }
        };
        let label = target.label().to_owned();
        let handler = Rc::new(WindowDrop {
            window: target,
            paths: RefCell::default(),
            last: Cell::default(),
        });
        let registration = files_win::register_drop_target(hwnd, handler);
        TARGETS.with(|targets| targets.borrow_mut().insert(label, registration));
    });
    if let Err(e) = queued {
        tracing::warn!(error = %e, "the window takes no drops");
    }
}

/// The window is going: its drop targets go with it. On the main thread.
pub fn forget(label: &str) {
    TARGETS.with(|targets| targets.borrow_mut().remove(label));
}

fn window_error(e: tauri::Error) -> IpcError {
    IpcError::new(ErrorCode::Internal, "The window couldn't start the drag.")
        .with_detail(e.to_string())
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drop_lands_in_the_pane_under_the_point() {
        let here = tempfile::tempdir().unwrap();
        let file = here.path().join("a.txt");
        std::fs::write(&file, "x").unwrap();
        let zones = [DropZone {
            left: 0.0,
            top: 0.0,
            right: 100.0,
            bottom: 100.0,
            folder: here.path().display().to_string(),
        }];
        let from = std::slice::from_ref(&file);
        let plain = DragKeys::default();
        assert_eq!(
            effect_in(&zones, from, (50, 50), plain, Effects::ALL),
            DropEffect::Move,
            "the same drive"
        );
        let ctrl = DragKeys {
            ctrl: true,
            ..plain
        };
        assert_eq!(
            effect_in(&zones, from, (50, 50), ctrl, Effects::ALL),
            DropEffect::Copy
        );
        assert_eq!(
            effect_in(&zones, from, (150, 50), plain, Effects::ALL),
            DropEffect::None,
            "outside every pane, or in This PC, which has no zone"
        );
        assert_eq!(
            effect_in(&[], from, (50, 50), plain, Effects::ALL),
            DropEffect::None,
            "before the page says where its panes are"
        );
    }

    #[test]
    fn a_move_is_reported_as_a_copy_so_the_source_keeps_its_hands_off() {
        assert_eq!(reported(DropEffect::Move), DropEffect::Copy);
        assert_eq!(reported(DropEffect::Copy), DropEffect::Copy);
        assert_eq!(reported(DropEffect::Link), DropEffect::Link);
    }
}
