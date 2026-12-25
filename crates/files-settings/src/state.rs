use files_core::SortField;
use serde::{Deserialize, Serialize};

use crate::paths::DataDir;
use crate::store::{EditError, SettingsProblem, TomlStore};

/// `state.toml`: session state Files writes itself; never a preference (DESIGN 8.3, B-6).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct State {
    pub version: u32,
    pub frame: FrameState,
    /// Empty until a layout is saved; the UI then opens its own.
    #[serde(rename = "pane")]
    pub panes: Vec<PaneState>,
    pub flags: Flags,
}

impl Default for State {
    fn default() -> Self {
        Self {
            version: 1,
            frame: FrameState::default(),
            panes: Vec::new(),
            flags: Flags::default(),
        }
    }
}

impl State {
    /// A missing file gives the defaults. A broken one gives the defaults and the
    /// problem; the next save replaces it, keeping its text as `state.toml.bak`.
    pub fn load(dir: &DataDir) -> (State, Option<SettingsProblem>) {
        match TomlStore::open(&dir.state()).and_then(|store| store.typed::<State>()) {
            Ok(state) => (state, None),
            Err(problem) => (State::default(), Some(problem)),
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
}

impl Default for FrameState {
    fn default() -> Self {
        Self {
            source: 0,
            split: 0.5,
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
    let path = dir.state();
    let own = |message: String| EditError::from(SettingsProblem::whole_file(&path, message));
    let text = toml::to_string(&Layout { frame, panes }).map_err(|e| own(e.to_string()))?;
    let layout = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|e| own(e.to_string()))?;
    TomlStore::edit_or_reset(&path, |store| {
        // A later version migrates by this number (DESIGN 8.7).
        if !store.contains("version") {
            store.set("version", toml_edit::value(1))?;
        }
        for key in ["frame", "pane"] {
            match layout.get(key) {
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
