//! The main window, built from tauri.conf.json (where `create` is false) so it opens in
//! the theme the settings ask for: index.html starts dark, and without this a
//! light-theme user saw dark frames until the settings arrived.

use files_settings::Theme;
use tauri::utils::config::Color;

pub fn build_main(app: &tauri::App, theme: Theme) -> Result<(), Box<dyn std::error::Error>> {
    let config = app
        .config()
        .app
        .windows
        .iter()
        .find(|w| w.label == "main")
        .cloned()
        .ok_or("tauri.conf.json has no window labelled main")?;
    let is_dark = starts_dark(theme, files_win::apps_use_light_theme);
    tauri::WebviewWindowBuilder::from_config(app.handle(), &config)?
        .initialization_script(theme_script(is_dark))
        .background_color(background(is_dark))
        .build()?;
    Ok(())
}

/// "Follow Windows" asks Windows now; once loaded, the page keeps following it.
fn starts_dark(theme: Theme, windows_is_light: impl FnOnce() -> bool) -> bool {
    match theme {
        Theme::Dark => true,
        Theme::Light => false,
        Theme::System => !windows_is_light(),
    }
}

/// Runs before any page script and sets `data-theme` as soon as `<html>` exists, which
/// is before the first frame is drawn.
fn theme_script(is_dark: bool) -> String {
    let theme = if is_dark { "dark" } else { "light" };
    format!(
        r#"(() => {{
  const apply = () => {{ document.documentElement.dataset.theme = "{theme}"; }};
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
    fn follow_windows_starts_in_windows_own_mode() {
        assert!(starts_dark(Theme::Dark, || true));
        assert!(!starts_dark(Theme::Light, || false));
        assert!(!starts_dark(Theme::System, || true));
        assert!(starts_dark(Theme::System, || false));
    }

    #[test]
    fn the_script_sets_the_theme_it_was_given() {
        assert!(theme_script(false).contains(r#"dataset.theme = "light""#));
        assert!(theme_script(true).contains(r#"dataset.theme = "dark""#));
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
