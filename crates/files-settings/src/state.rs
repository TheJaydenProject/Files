use files_core::SortField;
use serde::{Deserialize, Serialize};
use toml::value::Datetime;

use crate::paths::DataDir;
use crate::store::{EditError, SettingsProblem, TomlStore};

/// `state.toml`: session state Files writes itself; never a preference (DESIGN 8.3, B-6).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct State {
    pub version: u32,
    pub window: WindowState,
    pub frame: FrameState,
    /// Empty until a layout is saved; the UI then opens its own.
    #[serde(rename = "pane")]
    pub panes: Vec<PaneState>,
    /// The window reads these through their own commands, with times as numbers.
    #[specta(skip)]
    pub recent: RecentState,
    #[specta(skip)]
    pub palette: PaletteState,
    pub flags: Flags,
}

/// `[recent]`: the folders visited, ranked by visits that fade with time (capped at 200).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RecentState {
    pub folders: Vec<RecentFolder>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecentFolder {
    pub folder: String,
    pub visits: u32,
    /// The last visit, as a TOML date-time in UTC.
    pub last: Datetime,
}

/// `[palette]`: the commands the palette ran last, newest first (capped at 50).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PaletteState {
    pub commands: Vec<String>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            version: 1,
            window: WindowState::default(),
            frame: FrameState::default(),
            panes: Vec::new(),
            recent: RecentState::default(),
            palette: PaletteState::default(),
            flags: Flags::default(),
        }
    }
}

impl State {
    /// A missing file gives the defaults. Each section is read on its own, so a bad value
    /// costs only its section, which starts afresh and is named in the problem (final
    /// review I-6). A file that doesn't parse at all gives the defaults and the problem;
    /// the next save replaces it and keeps its text as `state.toml.broken`.
    pub fn load(dir: &DataDir) -> (State, Option<SettingsProblem>) {
        let path = dir.state();
        let table = match TomlStore::open(&path).and_then(|store| {
            store
                .text()
                .parse::<toml::Table>()
                .map_err(|e| SettingsProblem::whole_file(&path, e.to_string()))
        }) {
            Ok(table) => table,
            Err(problem) => return (State::default(), Some(problem)),
        };
        let mut bad = Vec::new();
        let state = State {
            version: table
                .get("version")
                .and_then(toml::Value::as_integer)
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(1),
            window: section(&table, "window", &mut bad),
            frame: section(&table, "frame", &mut bad),
            panes: section(&table, "pane", &mut bad),
            recent: section(&table, "recent", &mut bad),
            palette: section(&table, "palette", &mut bad),
            flags: section(&table, "flags", &mut bad),
        };
        let problem = (!bad.is_empty()).then(|| {
            SettingsProblem::whole_file(
                &path,
                format!(
                    "these parts couldn't be read and start afresh: {}",
                    bad.join("; ")
                ),
            )
        });
        (state, problem)
    }
}

/// Section `key`, or its default when it's missing or can't be read; one that can't is
/// named in `bad`.
fn section<T: serde::de::DeserializeOwned + Default>(
    table: &toml::Table,
    key: &str,
    bad: &mut Vec<String>,
) -> T {
    let Some(value) = table.get(key) else {
        return T::default();
    };
    value
        .clone()
        .try_into()
        .unwrap_or_else(|e: toml::de::Error| {
            bad.push(format!("[{key}] {}", e.message().trim()));
            T::default()
        })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct WindowState {
    /// Window tabs share one window's titlebar.
    pub tabbed: bool,
    /// One per window tab.
    #[serde(rename = "tab")]
    pub tabs: Vec<WindowGeometry>,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            tabbed: true,
            tabs: Vec::new(),
        }
    }
}

/// Where a window was: its outer edges in physical pixels, the monitor it was on (its
/// device name, such as `\\.\DISPLAY1`) and whether it was maximized. A maximized
/// window keeps the edges it restores to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct WindowGeometry {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub monitor: String,
    pub maximized: bool,
}

impl Default for WindowGeometry {
    fn default() -> Self {
        Self {
            x: 120,
            y: 80,
            w: 1400,
            h: 900,
            monitor: String::new(),
            maximized: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct FrameState {
    /// The source (active) pane: 0 is the left one.
    pub source: u8,
    /// The left pane's share of the width.
    pub split: f64,
    /// Whether the folder tree is shown (F9).
    pub tree: bool,
}

impl Default for FrameState {
    fn default() -> Self {
        Self {
            source: 0,
            split: 0.5,
            tree: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct PaneState {
    #[serde(rename = "tab")]
    pub tabs: Vec<TabState>,
    /// The tab shown, as an index into `tabs`.
    pub active: u32,
}

impl PaneState {
    /// One tab, showing `place`.
    pub fn at(place: impl Into<String>) -> PaneState {
        PaneState {
            tabs: vec![TabState {
                place: place.into(),
                ..TabState::default()
            }],
            active: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct TabState {
    pub place: String,
    /// `details`, `detailsThumbs`, `thumbnails`, `tiles`, `large`, `small` or `list`.
    pub view: String,
    pub sort: SortField,
    pub descending: bool,
    pub folders_first: bool,
    pub group: String,
    pub zoom: u32,
    pub columns: Vec<String>,
}

impl Default for TabState {
    fn default() -> Self {
        Self {
            place: String::new(),
            view: "details".into(),
            sort: SortField::Name,
            descending: false,
            folders_first: true,
            group: "none".into(),
            zoom: 100,
            columns: ["name", "size", "type", "modified", "attr"]
                .map(String::from)
                .into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct Flags {
    pub tray_told: bool,
}

/// Saves the window layout (`[frame]` and `[[pane]]`) and leaves the rest of
/// `state.toml` as it is, so sections this version doesn't know survive.
pub fn save_layout(
    dir: &DataDir,
    frame: &FrameState,
    panes: &[PaneState],
) -> Result<(), EditError> {
    #[derive(Serialize)]
    struct Layout<'a> {
        frame: &'a FrameState,
        #[serde(rename = "pane")]
        panes: &'a [PaneState],
    }
    save_keys(dir, &Layout { frame, panes }, &["frame", "pane"])
}

/// Saves `[recent]` and keeps the rest of `state.toml`.
pub fn save_recent(dir: &DataDir, recent: &RecentState) -> Result<(), EditError> {
    #[derive(Serialize)]
    struct Recent<'a> {
        recent: &'a RecentState,
    }
    save_keys(dir, &Recent { recent }, &["recent"])
}

/// Saves `[palette]` and keeps the rest of `state.toml`.
pub fn save_palette(dir: &DataDir, palette: &PaletteState) -> Result<(), EditError> {
    #[derive(Serialize)]
    struct Palette<'a> {
        palette: &'a PaletteState,
    }
    save_keys(dir, &Palette { palette }, &["palette"])
}

/// Saves where the windows are (`[window]`) and keeps the rest of `state.toml`.
pub fn save_window(dir: &DataDir, window: &WindowState) -> Result<(), EditError> {
    #[derive(Serialize)]
    struct Window<'a> {
        window: &'a WindowState,
    }
    save_keys(dir, &Window { window }, &["window"])
}

/// Writes `keys`, taken from `value` serialized as a TOML document, into `state.toml`
/// and changes nothing else there.
fn save_keys(dir: &DataDir, value: &impl Serialize, keys: &[&str]) -> Result<(), EditError> {
    let path = dir.state();
    let own = |message: String| EditError::from(SettingsProblem::whole_file(&path, message));
    let text = toml::to_string(value).map_err(|e| own(e.to_string()))?;
    let doc = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|e| own(e.to_string()))?;
    TomlStore::edit_or_reset(&path, |store| {
        // A later version migrates by this number (DESIGN 8.7).
        if !store.contains("version") {
            store.set("version", toml_edit::value(1))?;
        }
        for key in keys {
            match doc.get(key) {
                Some(item) => store.set(key, item.clone())?,
                None => store.remove(key),
            }
        }
        Ok(())
    })
    .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_layout_uses_design_key_names() {
        let state = State {
            panes: vec![PaneState::at(r"C:\Users\u")],
            ..Default::default()
        };
        let text = toml::to_string(&state).unwrap();
        for k in [
            "[frame]",
            "split =",
            "[[pane]]",
            "[[pane.tab]]",
            "place =",
            "folders_first =",
        ] {
            assert!(text.contains(k), "{k} is missing from:\n{text}");
        }
    }
}
