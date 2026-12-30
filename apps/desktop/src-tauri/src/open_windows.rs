//! The open windows and their window tabs, kept in `state.toml` (DESIGN 8.3): each
//! window's layout as its page last sent it and where the window is, in the order the
//! windows opened, written together at most once per interval.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use files_settings::{SavedWindow, WindowGeometry};

use crate::coalesce::Coalescer;
use crate::commands::layout::WindowLayoutDto;

pub struct OpenWindows {
    inner: Mutex<Inner>,
    saver: Coalescer<Vec<SavedWindow>>,
}

struct Inner {
    windows: Vec<OpenWindow>,
    made: u32,
}

struct OpenWindow {
    label: String,
    /// Where it is; None until known. A maximized window keeps the edges it restores to.
    geometry: Option<WindowGeometry>,
    /// Its edges when it was last not maximized.
    normal: Option<WindowGeometry>,
    layout: WindowLayoutDto,
}

impl OpenWindows {
    /// The saved windows, the first named `main` and the rest `files-2` on. With none
    /// saved, one main window opens with no layout yet, which the page fills in.
    pub fn new(
        saved: Vec<SavedWindow>,
        interval: Duration,
        write: impl Fn(&Vec<SavedWindow>) + Send + Sync + 'static,
    ) -> Self {
        let mut inner = Inner {
            windows: Vec::new(),
            made: 0,
        };
        for window in saved {
            let label = inner.next_label();
            inner.windows.push(OpenWindow {
                label,
                normal: (!window.geometry.maximized).then(|| window.geometry.clone()),
                geometry: Some(window.geometry),
                layout: WindowLayoutDto {
                    tabs: window.tabs.into_iter().map(Into::into).collect(),
                    active: window.active,
                },
            });
        }
        if inner.windows.is_empty() {
            let label = inner.next_label();
            inner.windows.push(OpenWindow {
                label,
                geometry: None,
                normal: None,
                layout: WindowLayoutDto::default(),
            });
        }
        Self {
            inner: Mutex::new(inner),
            saver: Coalescer::new(interval, write),
        }
    }

    /// Each window to open at start-up, `main` first, with where it was (None: where
    /// Windows puts a new window).
    pub fn starts(&self) -> Vec<(String, Option<WindowGeometry>)> {
        self.lock()
            .windows
            .iter()
            .map(|w| (w.label.clone(), w.geometry.clone()))
            .collect()
    }

    /// Names a window about to open with `layout`, at `place` when given.
    pub fn open(&self, layout: WindowLayoutDto, place: Option<WindowGeometry>) -> String {
        let mut inner = self.lock();
        let label = inner.next_label();
        inner.windows.push(OpenWindow {
            label: label.clone(),
            normal: place.clone(),
            geometry: place,
            layout,
        });
        self.save(&inner);
        label
    }

    /// The layout `label` opens with, or last sent: a reloaded page gets its own back.
    pub fn layout(&self, label: &str) -> WindowLayoutDto {
        self.lock()
            .windows
            .iter()
            .find(|w| w.label == label)
            .map(|w| w.layout.clone())
            .unwrap_or_default()
    }

    pub fn set_layout(&self, label: &str, layout: WindowLayoutDto) {
        self.change(label, |w| w.layout = layout);
    }

    /// Where `label` is now. While maximized it keeps the edges it restores to.
    pub fn moved(&self, label: &str, now: WindowGeometry) {
        self.change(label, |w| {
            if !now.maximized {
                w.normal = Some(now.clone());
                w.geometry = Some(now);
                return;
            }
            w.geometry = Some(match &w.normal {
                Some(edges) => WindowGeometry {
                    monitor: now.monitor,
                    maximized: true,
                    ..edges.clone()
                },
                None => now,
            });
        });
    }

    /// A window the user closed: forgotten unless it is the last one open, which the
    /// next start opens again.
    pub fn close(&self, label: &str) {
        let mut inner = self.lock();
        if inner.windows.len() > 1 {
            inner.windows.retain(|w| w.label != label);
            self.save(&inner);
        }
    }

    /// A window that didn't open after all.
    pub fn forget(&self, label: &str) {
        let mut inner = self.lock();
        inner.windows.retain(|w| w.label != label);
        self.save(&inner);
    }

    /// Writes what is pending now (when Files exits).
    pub fn flush(&self) {
        self.saver.flush();
    }

    fn change(&self, label: &str, edit: impl FnOnce(&mut OpenWindow)) {
        let mut inner = self.lock();
        let Some(window) = inner.windows.iter_mut().find(|w| w.label == label) else {
            return;
        };
        edit(window);
        self.save(&inner);
    }

    /// Queues every window for state.toml, in the order they opened.
    fn save(&self, inner: &Inner) {
        let windows = inner
            .windows
            .iter()
            .map(|w| SavedWindow {
                geometry: w.geometry.clone().unwrap_or_default(),
                active: w.layout.active,
                tabs: w.layout.tabs.iter().map(Into::into).collect(),
            })
            .collect();
        self.saver.save(windows);
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Inner {
    /// `main` for the first window, then `files-2`, `files-3` and on, never reused.
    fn next_label(&mut self) -> String {
        self.made += 1;
        if self.made == 1 {
            "main".to_owned()
        } else {
            format!("files-{}", self.made)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use files_settings::{FrameState, PaneState, WindowTabState};

    use super::*;
    use crate::commands::layout::LayoutDto;

    /// A window tab showing `place` in its left pane.
    fn tab(place: &str) -> WindowTabState {
        WindowTabState {
            frame: FrameState::default(),
            panes: vec![PaneState::at(place), PaneState::at("")],
        }
    }

    fn at(x: i32, maximized: bool) -> WindowGeometry {
        WindowGeometry {
            x,
            y: 10,
            w: 800,
            h: 600,
            monitor: format!("DISPLAY{x}"),
            maximized,
        }
    }

    fn saved(x: i32, place: &str) -> SavedWindow {
        SavedWindow {
            geometry: at(x, false),
            active: 0,
            tabs: vec![tab(place)],
        }
    }

    fn layout_of(place: &str) -> WindowLayoutDto {
        let t = tab(place);
        WindowLayoutDto {
            tabs: vec![LayoutDto {
                frame: t.frame,
                panes: t.panes,
            }],
            active: 0,
        }
    }

    /// Open windows whose writes land in a list; only `flush` writes within a test.
    fn open_windows(saved: Vec<SavedWindow>) -> (OpenWindows, Arc<Mutex<Vec<Vec<SavedWindow>>>>) {
        let written = Arc::new(Mutex::new(Vec::new()));
        let sink = written.clone();
        let w = OpenWindows::new(
            saved,
            Duration::from_secs(60),
            move |v: &Vec<SavedWindow>| {
                sink.lock().unwrap().push(v.clone());
            },
        );
        (w, written)
    }

    fn last(written: &Mutex<Vec<Vec<SavedWindow>>>) -> Vec<SavedWindow> {
        written.lock().unwrap().last().cloned().unwrap_or_default()
    }

    fn first_place(layout: &WindowLayoutDto) -> &str {
        &layout.tabs[0].panes[0].tabs[0].place
    }

    #[test]
    fn saved_windows_open_main_first_each_with_its_layout() {
        let (w, _) = open_windows(vec![saved(1, r"C:\a"), saved(2, r"D:\b")]);
        let starts = w.starts();
        let labels: Vec<&str> = starts.iter().map(|(l, _)| l.as_str()).collect();
        assert_eq!(labels, ["main", "files-2"]);
        assert_eq!(starts[1].1.as_ref().map(|g| g.x), Some(2));
        assert_eq!(first_place(&w.layout("files-2")), r"D:\b");
        assert_eq!(first_place(&w.layout("main")), r"C:\a");
    }

    #[test]
    fn with_nothing_saved_one_main_window_opens_with_no_layout() {
        let (w, _) = open_windows(Vec::new());
        assert_eq!(w.starts(), [("main".to_owned(), None)]);
        assert!(w.layout("main").tabs.is_empty());
        assert!(w.layout("nowhere").tabs.is_empty());
    }

    #[test]
    fn a_window_closed_while_others_stay_is_forgotten_but_the_last_is_kept() {
        let (w, written) = open_windows(vec![saved(1, r"C:\a"), saved(2, r"D:\b")]);
        w.close("files-2");
        w.flush();
        let after = last(&written);
        assert_eq!(after.len(), 1, "{after:?}");
        assert_eq!(after[0].geometry.x, 1);
        w.close("main");
        w.set_layout("main", layout_of(r"C:\later"));
        w.flush();
        let kept = last(&written);
        assert_eq!(kept.len(), 1, "the last window closed opens next time");
        assert_eq!(kept[0].tabs[0].panes[0].tabs[0].place, r"C:\later");
    }

    #[test]
    fn new_windows_are_kept_after_the_ones_before_them() {
        let (w, written) = open_windows(vec![saved(1, r"C:\a")]);
        let label = w.open(layout_of(r"E:\c"), Some(at(3, false)));
        assert_eq!(label, "files-2");
        assert_eq!(first_place(&w.layout(&label)), r"E:\c");
        w.set_layout("main", layout_of(r"C:\moved"));
        w.flush();
        let after = last(&written);
        let places: Vec<&str> = after
            .iter()
            .map(|s| s.tabs[0].panes[0].tabs[0].place.as_str())
            .collect();
        assert_eq!(places, [r"C:\moved", r"E:\c"]);
        assert_eq!(after[1].geometry.x, 3);
        w.forget(&label);
        w.flush();
        assert_eq!(
            last(&written).len(),
            1,
            "a window that didn't open isn't kept"
        );
    }

    #[test]
    fn a_closed_window_s_label_is_never_given_again() {
        // The net question queue names a window by its label alone (review G29): a label
        // given twice would hand a closed window's questions to a new one.
        let (w, _) = open_windows(vec![saved(1, r"C:\a"), saved(2, r"D:\b")]);
        w.close("files-2");
        assert_eq!(w.open(layout_of(r"E:\c"), None), "files-3");
        w.forget("files-3");
        assert_eq!(w.open(layout_of(r"E:\d"), None), "files-4");
    }

    #[test]
    fn a_maximized_window_keeps_the_edges_it_restores_to() {
        let (w, written) = open_windows(Vec::new());
        w.moved("main", at(5, false));
        w.moved(
            "main",
            WindowGeometry {
                x: -8,
                w: 1920,
                ..at(6, true)
            },
        );
        w.flush();
        let g = &last(&written)[0].geometry;
        assert_eq!((g.x, g.w, g.maximized), (5, 800, true));
        assert_eq!(g.monitor, "DISPLAY6", "on the monitor it is maximized on");
    }
}
