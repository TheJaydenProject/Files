//! The main window, built from tauri.conf.json (where `create` is false and `visible`
//! false) so it opens in the theme and material the settings ask for, where it was last
//! time: index.html starts dark, and without this a light-theme user saw dark frames
//! until the settings arrived.

use files_settings::{LookConfig, Material, Theme, WindowGeometry};
use files_win::{Rect, visible_rect};
use tauri::utils::config::{Color, WindowEffectsConfig};
use tauri::window::{Effect, EffectsBuilder};
use tauri::{Manager, PhysicalPosition, PhysicalSize};

/// A window like the main one, named `label`, opened at `place` when given.
pub fn build_window(
    handle: &tauri::AppHandle,
    label: &str,
    look: &LookConfig,
    place: Option<&WindowGeometry>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut config = handle
        .config()
        .app
        .windows
        .iter()
        .find(|w| w.label == "main")
        .cloned()
        .ok_or("tauri.conf.json has no window labelled main")?;
    label.clone_into(&mut config.label);
    let is_dark = starts_dark(look.theme, files_win::apps_use_light_theme);
    let mut builder = tauri::WebviewWindowBuilder::from_config(handle, &config)?
        .initialization_script(look_script(is_dark, look.material))
        .background_color(webview_background(is_dark, look.material));
    // A viewer or reader shows its document and nothing else: a link in a PDF or book
    // can't turn the window into a web page with no way back (final review I4).
    if crate::commands::readers::is_document_window(label) {
        builder = builder
            .on_navigation(|url| stays_in_app(url.as_str()))
            .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny);
    }
    let window = builder.build()?;
    handle.state::<crate::AppState>().net.window_opened(label);
    crate::commands::dragdrop::take_drops(&window);
    if let Some(place) = place {
        restore(&window, place);
    }
    apply_look(&window, look);
    // Shown last, so it never appears in the wrong place or without its material.
    window.show()?;
    Ok(())
}

/// Whether a document window may go to `url`: Files' own pages only (the app's origin,
/// or the dev server's while developing).
pub fn stays_in_app(url: &str) -> bool {
    ["http://tauri.localhost/", "http://localhost:1420/"]
        .iter()
        .any(|origin| url.starts_with(origin))
        || url == "http://tauri.localhost"
}

/// Puts the window back where it was, onto a monitor that still exists if its old one
/// is gone (a laptop taken off its dock), and maximizes it again if it was.
fn restore(window: &tauri::WebviewWindow, saved: &WindowGeometry) {
    let monitors: Vec<Rect> = window
        .available_monitors()
        .unwrap_or_default()
        .iter()
        .map(|m| {
            let area = m.work_area();
            rect_at(
                area.position.x,
                area.position.y,
                area.size.width,
                area.size.height,
            )
        })
        .collect();
    let r = visible_rect(rect_at(saved.x, saved.y, saved.w, saved.h), &monitors);
    let size = PhysicalSize::new(r.width().unsigned_abs(), r.height().unsigned_abs());
    let placed = window
        .set_position(PhysicalPosition::new(r.left, r.top))
        .and_then(|()| window.set_size(size));
    if let Err(e) = placed {
        tracing::warn!(error = %e, "the window couldn't go back where it was");
    }
    if saved.maximized
        && let Err(e) = window.maximize()
    {
        tracing::warn!(error = %e, "the window couldn't be maximized again");
    }
}

fn rect_at(x: i32, y: i32, w: u32, h: u32) -> Rect {
    let w = i32::try_from(w).unwrap_or(i32::MAX);
    let h = i32::try_from(h).unwrap_or(i32::MAX);
    Rect {
        left: x,
        top: y,
        right: x.saturating_add(w),
        bottom: y.saturating_add(h),
    }
}

/// Where a window is now; None while it is minimized, when Windows parks it far off
/// screen. A maximized window reports its maximized edges here; the caller keeps the
/// edges it restores to.
pub fn geometry_of(window: &tauri::Window) -> Option<WindowGeometry> {
    if window.is_minimized().unwrap_or(false) {
        return None;
    }
    let position = window.outer_position().ok()?;
    let size = window.inner_size().ok()?;
    let monitor = window
        .current_monitor()
        .ok()
        .flatten()
        .and_then(|m| m.name().cloned())
        .unwrap_or_default();
    Some(WindowGeometry {
        x: position.x,
        y: position.y,
        w: size.width,
        h: size.height,
        monitor,
        maximized: window.is_maximized().unwrap_or(false),
    })
}

/// Applies the theme and material to every open window, live.
pub fn apply_look_everywhere(app: &tauri::AppHandle, look: &LookConfig) {
    for window in app.webview_windows().values() {
        apply_look(window, look);
    }
}

/// The material behind the page, the webview's own background (clear wherever a
/// material should show) and the window's theme, which tints the material.
/// The window a launch comes to: the main window if it's open, else any.
pub fn front_window(app: &tauri::AppHandle) -> Option<tauri::WebviewWindow> {
    let mut windows = app.webview_windows();
    windows
        .remove("main")
        .or_else(|| windows.into_values().next())
}

/// Whether only viewers and readers are open (a first launch for a PDF or book): Files'
/// own windows are still to come.
pub fn only_documents_open<'a>(labels: impl IntoIterator<Item = &'a str>) -> bool {
    labels
        .into_iter()
        .all(crate::commands::readers::is_document_window)
}

/// Brings Files itself forward (a later launch, the tray's Show): last time's windows
/// first when only a reader or viewer is open, as a first launch for a PDF or book
/// leaves it (final review F39), then the front window.
pub fn show_files(app: &tauri::AppHandle) {
    if only_documents_open(app.webview_windows().keys().map(String::as_str)) {
        let state = app.state::<crate::AppState>();
        let look = state.settings.config().look.clone();
        for (label, place) in state.windows.starts().iter().rev() {
            if let Err(e) = build_window(app, label, &look, place.as_ref()) {
                tracing::warn!(error = %e, window = label, "a window from last time didn't open");
                state.windows.forget(label);
            }
        }
    }
    bring_forward(app);
}

/// Brings Files to the front for a launch it was handed (DESIGN §7.3): the front window,
/// shown, and restored if it was minimized.
pub fn bring_forward(app: &tauri::AppHandle) {
    if let Some(window) = front_window(app) {
        bring_window_forward(&window);
    }
}

/// Brings `window` forward: shown, restored if it was minimized, and focused.
pub fn bring_window_forward(window: &tauri::WebviewWindow) {
    let _ = window.unminimize();
    let _ = window.show();
    let _ = window.set_focus();
}

/// The window that asks Files' exit and switch questions, chosen once, so the window
/// brought forward is the one asked (review H3): the one with the focus, else main, else
/// the pane window with the lowest number, else the first by label; None with no window.
pub fn asking_label<'a>(windows: impl IntoIterator<Item = (&'a str, bool)>) -> Option<String> {
    let windows: Vec<(&str, bool)> = windows.into_iter().collect();
    if let Some((label, _)) = windows.iter().find(|(_, is_focused)| *is_focused) {
        return Some((*label).to_owned());
    }
    if windows.iter().any(|(label, _)| *label == "main") {
        return Some("main".to_owned());
    }
    let pane_number = |label: &str| {
        label
            .strip_prefix("files-")
            .and_then(|n| n.parse::<u64>().ok())
    };
    let lowest_pane = windows
        .iter()
        .filter_map(|(label, _)| pane_number(label).map(|n| (n, *label)))
        .min();
    if let Some((_, label)) = lowest_pane {
        return Some(label.to_owned());
    }
    windows
        .iter()
        .map(|(label, _)| *label)
        .min()
        .map(str::to_owned)
}

/// The window `asking_label` chooses among the ones open now.
pub fn asking_window(app: &tauri::AppHandle) -> Option<tauri::WebviewWindow> {
    let windows = app.webview_windows();
    let label = asking_label(
        windows
            .iter()
            .map(|(label, window)| (label.as_str(), window.is_focused().unwrap_or(false))),
    )?;
    windows.get(&label).cloned()
}

/// Where a new window opens: down and right of the front window, on its monitor, as
/// Explorer cascades its windows; None when no window is open.
pub fn cascaded_place(app: &tauri::AppHandle) -> Option<WindowGeometry> {
    let front = front_window(app)?;
    let now = geometry_of(&front.as_ref().window())?;
    Some(cascade_from(&now))
}

/// A new window's place beside a window at `now`: down and right of it, on its monitor,
/// restored even when that one is maximized.
pub fn cascade_from(now: &WindowGeometry) -> WindowGeometry {
    const STEP: i32 = 32;
    WindowGeometry {
        x: now.x + STEP,
        y: now.y + STEP,
        maximized: false,
        ..now.clone()
    }
}

fn apply_look(window: &tauri::WebviewWindow, look: &LookConfig) {
    let is_dark = starts_dark(look.theme, files_win::apps_use_light_theme);
    let theme = match look.theme {
        Theme::Dark => Some(tauri::Theme::Dark),
        Theme::Light => Some(tauri::Theme::Light),
        Theme::System => None,
    };
    let applied = window
        .set_theme(theme)
        .and_then(|()| window.set_effects(effects(look.material, look.theme)))
        .and_then(|()| {
            window.set_background_color(Some(webview_background(is_dark, look.material)))
        })
        .and_then(|()| window.set_zoom(window_zoom(look.scale)));
    if let Err(e) = applied {
        tracing::warn!(error = %e, "the window's theme, material or zoom didn't change");
    }
}

/// `look.scale` as the webview's zoom: 0.5 to 3.0, and the normal size for a value that
/// isn't a number (a hand edit gone wrong).
pub(crate) fn window_zoom(scale: f64) -> f64 {
    if scale.is_nan() {
        return 1.0;
    }
    scale.clamp(0.5, 3.0)
}

/// Mica and Mica Alt follow the theme Files uses; "Follow Windows" lets Windows decide.
fn effects(material: Material, theme: Theme) -> Option<WindowEffectsConfig> {
    let effect = match (material, theme) {
        (Material::None, _) => return None,
        (Material::Mica, Theme::Dark) => Effect::MicaDark,
        (Material::Mica, Theme::Light) => Effect::MicaLight,
        (Material::Mica, Theme::System) => Effect::Mica,
        (Material::MicaAlt, Theme::Dark) => Effect::TabbedDark,
        (Material::MicaAlt, Theme::Light) => Effect::TabbedLight,
        (Material::MicaAlt, Theme::System) => Effect::Tabbed,
        (Material::Acrylic, _) => Effect::Acrylic,
        (Material::Blur, _) => Effect::Blur,
    };
    Some(EffectsBuilder::new().effect(effect).build())
}

/// What shows where the page is see-through: clear for a material, else the page's own
/// background, so nothing flashes before the page paints.
fn webview_background(is_dark: bool, material: Material) -> Color {
    match material {
        Material::None => background(is_dark),
        _ => Color(0, 0, 0, 0),
    }
}

fn material_name(material: Material) -> &'static str {
    match material {
        Material::Mica => "mica",
        Material::MicaAlt => "mica-alt",
        Material::Acrylic => "acrylic",
        Material::Blur => "blur",
        Material::None => "none",
    }
}

/// "Follow Windows" asks Windows now; once loaded, the page keeps following it.
fn starts_dark(theme: Theme, windows_is_light: impl FnOnce() -> bool) -> bool {
    match theme {
        Theme::Dark => true,
        Theme::Light => false,
        Theme::System => !windows_is_light(),
    }
}

/// Runs before any page script and sets `data-theme` and `data-material` as soon as
/// `<html>` exists, which is before the first frame is drawn.
fn look_script(is_dark: bool, material: Material) -> String {
    let theme = if is_dark { "dark" } else { "light" };
    let material = material_name(material);
    format!(
        r#"(() => {{
  const apply = () => {{
    const root = document.documentElement;
    root.dataset.theme = "{theme}";
    root.dataset.material = "{material}";
  }};
  if (document.documentElement) {{ apply(); return; }}
  new MutationObserver((_, observer) => {{
    if (!document.documentElement) return;
    apply();
    observer.disconnect();
  }}).observe(document, {{ childList: true }});
}})();"#
    )
}

/// The page's `--bg` from tokens.css, shown before the page has painted anything.
fn background(is_dark: bool) -> Color {
    if is_dark {
        Color(0x1c, 0x1c, 0x1c, 0xff)
    } else {
        Color(0xf5, 0xf5, 0xf5, 0xff)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reader_or_viewer_never_leaves_files_own_pages() {
        for allowed in [
            "http://tauri.localhost/",
            "http://tauri.localhost/index.html",
            "http://tauri.localhost",
            "http://localhost:1420/",
        ] {
            assert!(stays_in_app(allowed), "{allowed}");
        }
        // A link in a PDF or book, or a page served by Files' own protocols.
        for refused in [
            "https://example.com/",
            "http://tauri.localhost.example.com/",
            "file:///C:/Windows/notepad.exe",
            "javascript:alert(1)",
            "http://files-file.localhost/0123456789abcdef0123456789abcdef",
            "about:blank",
        ] {
            assert!(!stays_in_app(refused), "{refused}");
        }
    }

    #[test]
    fn the_asking_window_is_chosen_once_and_the_same_every_time() {
        // Review H3: one choice for bringing forward and asking, never a HashMap's
        // order: the focused window, else main, else the lowest pane window, else any.
        assert_eq!(
            asking_label([("files-2", false), ("editor", true)]),
            Some("editor".into())
        );
        assert_eq!(
            asking_label([("files-3", false), ("viewer-1", false), ("main", false)]),
            Some("main".into())
        );
        assert_eq!(
            asking_label([("viewer-1", false), ("files-10", false), ("files-3", false)]),
            Some("files-3".into()),
            "by number, not as text"
        );
        for order in [
            [("pdf-1", false), ("editor", false), ("viewer-2", false)],
            [("viewer-2", false), ("pdf-1", false), ("editor", false)],
        ] {
            assert_eq!(asking_label(order), Some("editor".into()), "{order:?}");
        }
        assert_eq!(asking_label(std::iter::empty()), None);
    }

    #[test]
    fn files_own_windows_come_back_when_only_readers_are_open() {
        assert!(only_documents_open(["pdf-1"]));
        assert!(only_documents_open(["pdf-1", "book-2", "viewer-3"]));
        assert!(!only_documents_open(["pdf-1", "main"]));
        assert!(!only_documents_open(["files-2"]));
    }

    #[test]
    fn follow_windows_starts_in_windows_own_mode() {
        assert!(starts_dark(Theme::Dark, || true));
        assert!(!starts_dark(Theme::Light, || false));
        assert!(!starts_dark(Theme::System, || true));
        assert!(starts_dark(Theme::System, || false));
    }

    #[test]
    fn the_script_sets_the_theme_and_material_it_was_given() {
        let light = look_script(false, Material::MicaAlt);
        assert!(light.contains(r#"dataset.theme = "light""#), "{light}");
        assert!(
            light.contains(r#"dataset.material = "mica-alt""#),
            "{light}"
        );
        assert!(look_script(true, Material::None).contains(r#"dataset.theme = "dark""#));
    }

    #[test]
    fn materials_follow_the_theme_files_uses() {
        let effect = |material, theme| {
            effects(material, theme).and_then(|config| config.effects.first().copied())
        };
        assert_eq!(effect(Material::Mica, Theme::Dark), Some(Effect::MicaDark));
        assert_eq!(
            effect(Material::Mica, Theme::Light),
            Some(Effect::MicaLight)
        );
        assert_eq!(effect(Material::Mica, Theme::System), Some(Effect::Mica));
        assert_eq!(
            effect(Material::MicaAlt, Theme::Dark),
            Some(Effect::TabbedDark)
        );
        assert_eq!(
            effect(Material::MicaAlt, Theme::System),
            Some(Effect::Tabbed)
        );
        assert_eq!(
            effect(Material::Acrylic, Theme::Light),
            Some(Effect::Acrylic)
        );
        assert_eq!(effect(Material::Blur, Theme::Dark), Some(Effect::Blur));
        assert!(effects(Material::None, Theme::Dark).is_none());
    }

    #[test]
    fn the_window_zoom_stays_between_half_and_three_times() {
        assert_eq!(window_zoom(1.2), 1.2);
        assert_eq!(window_zoom(0.1), 0.5);
        assert_eq!(window_zoom(9.0), 3.0);
        assert_eq!(
            window_zoom(f64::NAN),
            1.0,
            "a broken value is the normal size"
        );
    }

    #[test]
    fn the_webview_is_clear_behind_a_material_and_solid_without_one() {
        assert_eq!(webview_background(true, Material::Mica).3, 0);
        assert_eq!(webview_background(true, Material::None), background(true));
    }

    #[test]
    fn the_background_matches_the_page_tokens() {
        // tokens.css gives --bg first for dark (:root), then for light.
        let tokens = include_str!("../../src/styles/tokens.css");
        let bg: Vec<&str> = tokens
            .lines()
            .filter_map(|l| l.trim().strip_prefix("--bg: #"))
            .map(|v| v.trim_end_matches(';'))
            .collect();
        let hex = |c: Color| format!("{:02x}{:02x}{:02x}", c.0, c.1, c.2);
        assert_eq!(bg, [hex(background(true)), hex(background(false))]);
    }
}
