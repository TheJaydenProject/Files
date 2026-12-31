use std::path::Path;

use files_core::SortField;
use serde::{Deserialize, Serialize};
use toml::value::Datetime;

use crate::paths::DataDir;
use crate::store::{EditError, SettingsProblem, TomlStore};

/// The shape `state.toml` is written in; version 1 had one window and one layout.
pub const STATE_VERSION: u32 = 2;

/// `state.toml`: session state Files writes itself; never a preference (DESIGN 8.3, B-6).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct State {
    pub version: u32,
    /// `[[window]]`: the windows open when Files last saved, the main one first. Empty
    /// until one is saved; one window then opens with the UI's own layout.
    #[serde(rename = "window")]
    #[specta(skip)]
    pub windows: Vec<SavedWindow>,
    /// The window reads these through their own commands, with times as numbers.
    #[specta(skip)]
    pub recent: RecentState,
    #[specta(skip)]
    pub palette: PaletteState,
    pub flags: Flags,
    #[specta(skip)]
    pub captures: CapturesState,
    /// `[ssh_keys]`: host keys pinned after you confirmed their fingerprints, by
    /// `host:port` (DESIGN 8.3, 11).
    #[specta(skip)]
    pub ssh_keys: std::collections::BTreeMap<String, String>,
    /// `[editor]`: the editor's tabs and its folder pane (DESIGN 8.3).
    pub editor: EditorState,
    /// `[link]`: the PCs allowed to see and drive this one (DESIGN 8.3).
    #[specta(skip)]
    pub link: LinkState,
    /// `[link_hosts]`: the Link key each PC opened by address held the first time, which
    /// its owner accepted, by `host:port`; a later open must find the same key.
    #[specta(skip)]
    pub link_hosts: std::collections::BTreeMap<String, String>,
    /// `[[workspace]]`: named window-tab layouts saved to open again (B-38).
    #[serde(rename = "workspace")]
    #[specta(skip)]
    pub workspaces: Vec<WorkspaceState>,
}

/// One `[[workspace]]` (B-38): its name and a saved copy of a window tab's `[frame]` and
/// `[[pane]]`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceState {
    pub name: String,
    #[serde(flatten)]
    pub layout: WindowTabState,
}

/// Saves `layout` as workspace `name`, replacing one of that name in any case, and keeps
/// the rest of `state.toml`, unreadable entries included.
pub fn save_workspace(dir: &DataDir, name: &str, layout: &WindowTabState) -> Result<(), EditError> {
    let saved = workspace_table(
        &dir.state(),
        &WorkspaceState {
            name: name.to_owned(),
            layout: layout.clone(),
        },
    )?;
    edit_workspaces(dir, |list| {
        match (0..list.len()).find(|&at| list.get(at).is_some_and(|t| is_named(t, name))) {
            Some(at) => {
                if let Some(kept) = list.get_mut(at) {
                    *kept = saved;
                }
            }
            None => list.push(saved),
        }
    })
}

/// Takes workspace `name` (in any case) out of `state.toml`; nothing else changes.
pub fn delete_workspace(dir: &DataDir, name: &str) -> Result<(), EditError> {
    let (state, _) = State::load(dir);
    if !state.workspaces.iter().any(|w| is_same_name(&w.name, name)) {
        return Ok(());
    }
    edit_workspaces(dir, |list| {
        while let Some(at) =
            (0..list.len()).find(|&at| list.get(at).is_some_and(|t| is_named(t, name)))
        {
            list.remove(at);
        }
    })
}

/// How many `[[workspace]]` entries in `state.toml` don't read as workspaces: they stay
/// in the file as they are, and the list of workspaces says so.
pub fn unreadable_workspaces(dir: &DataDir) -> usize {
    let Ok(table) = TomlStore::open(&dir.state()).and_then(|store| {
        store
            .text()
            .parse::<toml::Table>()
            .map_err(|e| SettingsProblem::whole_file(&dir.state(), e.to_string()))
    }) else {
        return 0;
    };
    let mut bad = Vec::new();
    let _: Vec<WorkspaceState> = entries(&table, "workspace", &mut bad);
    bad.len()
}

fn is_same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

fn is_named(table: &toml_edit::Table, name: &str) -> bool {
    table
        .get("name")
        .and_then(toml_edit::Item::as_str)
        .is_some_and(|kept| is_same_name(kept, name))
}

/// `saved` as one `[[workspace]]` table.
fn workspace_table(path: &Path, saved: &WorkspaceState) -> Result<toml_edit::Table, EditError> {
    #[derive(Serialize)]
    struct Doc<'a> {
        workspace: [&'a WorkspaceState; 1],
    }
    let own = |message: String| EditError::from(SettingsProblem::whole_file(path, message));
    let text = toml::to_string(&Doc { workspace: [saved] }).map_err(|e| own(e.to_string()))?;
    let mut doc = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|e| own(e.to_string()))?;
    match doc.remove("workspace") {
        Some(toml_edit::Item::ArrayOfTables(mut list)) if !list.is_empty() => Ok(list.remove(0)),
        _ => Err(own("the workspace didn't write as a table".to_owned())),
    }
}

/// Edits `[[workspace]]` as it is on disk now, under the state file's lock, as raw
/// tables: an entry that doesn't read as a workspace is kept as it is, so one bad entry
/// never costs the others (13A fix X28). An empty list leaves no key behind.
fn edit_workspaces(
    dir: &DataDir,
    change: impl FnOnce(&mut toml_edit::ArrayOfTables),
) -> Result<(), EditError> {
    TomlStore::edit_or_reset(&dir.state(), |store| {
        let is_list = matches!(
            store.doc_mut().get("workspace"),
            None | Some(toml_edit::Item::ArrayOfTables(_))
        );
        if !is_list {
            return Err(store.problem_here(
                "workspace isn't a list of [[workspace]] tables, so Files leaves it as it is"
                    .to_owned(),
            ));
        }
        // A later version migrates by this number (DESIGN 8.7).
        if !store.contains("version") {
            store.set("version", toml_edit::value(1))?;
        }
        let doc = store.doc_mut();
        let mut list = match doc.remove("workspace") {
            Some(toml_edit::Item::ArrayOfTables(list)) => list,
            _ => toml_edit::ArrayOfTables::new(),
        };
        change(&mut list);
        list.iter_mut().for_each(forget_positions);
        if !list.is_empty() {
            doc.insert("workspace", toml_edit::Item::ArrayOfTables(list));
        }
        Ok(())
    })
    .map(|_| ())
}

/// Lets `table`, and the tables inside it, be written where they stand in the document,
/// after the table before them: a position kept from the file, or from the document a new
/// entry was made in, would interleave one entry's `[[workspace.pane]]` with another's.
fn forget_positions(table: &mut toml_edit::Table) {
    table.set_position(None);
    for (_, item) in table.iter_mut() {
        match item {
            toml_edit::Item::Table(inner) => forget_positions(inner),
            toml_edit::Item::ArrayOfTables(list) => list.iter_mut().for_each(forget_positions),
            _ => {}
        }
    }
}

/// `[link]` in state.toml: `[[link.peer]]` (DESIGN 8.3).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LinkState {
    pub peer: Vec<LinkPeerState>,
}

/// One `[[link.peer]]` as written; files-link judges it.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LinkPeerState {
    /// Its Link id: the first 16 characters of its fingerprint, in lower case.
    pub id: String,
    pub name: String,
    /// Its Ed25519 public key, in base64.
    pub pubkey: String,
    pub fingerprint: String,
    /// `once` or `always`.
    pub allowed: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_seen: Option<Datetime>,
}

/// `[captures]` in state.toml (DESIGN Part II): `last = [x, y, w, h]`, the region last
/// grabbed, which "Capture the last region again" takes.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CapturesState {
    /// x, y, width and height in physical pixels of the virtual desktop; empty until a
    /// region is grabbed.
    pub last: Vec<i32>,
    /// The monitor layout `last` was grabbed on, as files-capture's `layout_key` writes
    /// it (B-35); empty in a state.toml from before it was kept.
    pub last_layout: String,
    /// The monitors `last` lay on when it was grabbed (`[x, y, width, height]` each): it
    /// is taken again at once only while they are all still there as they were (13A fix
    /// X25); empty in a state.toml from before they were kept.
    pub under: Vec<[i32; 4]>,
}

/// `[editor]` in state.toml: whether the folder pane shows, its width, and the tabs that
/// reopen next launch (`[[editor.tab]]`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct EditorState {
    pub tree: bool,
    pub tree_width: u32,
    #[serde(rename = "tab")]
    pub tabs: Vec<EditorTab>,
}

impl Default for EditorState {
    fn default() -> Self {
        Self {
            tree: true,
            tree_width: 260,
            tabs: Vec::new(),
        }
    }
}

/// One editor tab: its file, and where the cursor was (a position in the text).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct EditorTab {
    pub path: String,
    pub cursor: u32,
}

/// One window: where it was, which window tab it showed and its window tabs.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedWindow {
    #[serde(flatten)]
    pub geometry: WindowGeometry,
    /// The window tab shown, as an index into `tabs`.
    pub active: u32,
    #[serde(rename = "tab")]
    pub tabs: Vec<WindowTabState>,
}

/// One window tab: a frame and its panes, each with its own tabs.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowTabState {
    #[serde(flatten)]
    pub frame: FrameState,
    /// Empty when nothing was saved: the UI opens two panes at home.
    #[serde(rename = "pane")]
    pub panes: Vec<PaneState>,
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
            version: STATE_VERSION,
            windows: Vec::new(),
            recent: RecentState::default(),
            palette: PaletteState::default(),
            flags: Flags::default(),
            captures: CapturesState::default(),
            ssh_keys: std::collections::BTreeMap::new(),
            editor: EditorState::default(),
            link: LinkState::default(),
            link_hosts: std::collections::BTreeMap::new(),
            workspaces: Vec::new(),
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
                .unwrap_or(STATE_VERSION),
            windows: match table.get("window") {
                Some(toml::Value::Array(_)) => section(&table, "window", &mut bad),
                _ => windows_of_version_1(&table, &mut bad),
            },
            recent: section(&table, "recent", &mut bad),
            palette: section(&table, "palette", &mut bad),
            flags: section(&table, "flags", &mut bad),
            captures: section(&table, "captures", &mut bad),
            ssh_keys: section(&table, "ssh_keys", &mut bad),
            editor: section(&table, "editor", &mut bad),
            link: section(&table, "link", &mut bad),
            link_hosts: section(&table, "link_hosts", &mut bad),
            workspaces: entries(&table, "workspace", &mut bad),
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

/// Version 1 kept one window: `[window]` with its geometry as the first `[[window.tab]]`,
/// and one layout in `[frame]` and `[[pane]]`. They become one window with one window
/// tab; the next save writes them in the new shape and drops the old keys.
fn windows_of_version_1(table: &toml::Table, bad: &mut Vec<String>) -> Vec<SavedWindow> {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct OldWindow {
        #[serde(rename = "tab")]
        geometry: Vec<WindowGeometry>,
    }
    if !["window", "frame", "pane"]
        .iter()
        .any(|k| table.contains_key(*k))
    {
        return Vec::new();
    }
    let old: OldWindow = section(table, "window", bad);
    vec![SavedWindow {
        geometry: old.geometry.into_iter().next().unwrap_or_default(),
        active: 0,
        tabs: vec![WindowTabState {
            frame: section(table, "frame", bad),
            panes: section(table, "pane", bad),
        }],
    }]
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

/// The entries of list `key` that read, each on its own: one that doesn't is named in
/// `bad` by its place and costs only itself (13A fix X28).
fn entries<T: serde::de::DeserializeOwned>(
    table: &toml::Table,
    key: &str,
    bad: &mut Vec<String>,
) -> Vec<T> {
    let Some(value) = table.get(key) else {
        return Vec::new();
    };
    let Some(items) = value.as_array() else {
        bad.push(format!("[{key}] isn't a list"));
        return Vec::new();
    };
    items
        .iter()
        .enumerate()
        .filter_map(|(at, item)| {
            item.clone()
                .try_into()
                .map_err(|e: toml::de::Error| {
                    bad.push(format!("[{key} {}] {}", at + 1, e.message().trim()));
                })
                .ok()
        })
        .collect()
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
    /// "Keep the pane's zoom": a new view takes the zoom along instead of starting at 100%.
    pub keep_zoom: bool,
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
            keep_zoom: false,
            columns: ["name", "size", "type", "modified"]
                .map(String::from)
                .into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct Flags {
    pub tray_told: bool,
    /// When Files last asked for updates, in seconds since 1970 (0: never). It isn't set
    /// while a newer Files waits to install, so each start offers that again.
    #[specta(type = u32)]
    pub last_update_check: u64,
    /// The newest crash report Files has asked about, so it asks once.
    pub last_crash_seen: String,
}

/// Saves every window and its window tabs (`[[window]]`) and leaves the rest of
/// `state.toml` as it is, so sections this version doesn't know survive.
pub fn save_windows(dir: &DataDir, windows: &[SavedWindow]) -> Result<(), EditError> {
    #[derive(Serialize)]
    struct Windows<'a> {
        version: u32,
        #[serde(rename = "window")]
        windows: &'a [SavedWindow],
    }
    let value = Windows {
        version: STATE_VERSION,
        windows,
    };
    // Version 1's [frame] and [[pane]] aren't in `value`, so they go.
    save_keys(dir, &value, &["version", "window", "frame", "pane"])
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

/// Saves `[ssh_keys]`, the pinned host keys, and keeps the rest of `state.toml`.
pub fn save_ssh_keys(
    dir: &DataDir,
    keys: &std::collections::BTreeMap<String, String>,
) -> Result<(), EditError> {
    #[derive(Serialize)]
    struct Keys<'a> {
        ssh_keys: &'a std::collections::BTreeMap<String, String>,
    }
    save_keys(dir, &Keys { ssh_keys: keys }, &["ssh_keys"])
}

/// Sets (or, with None, removes) one `[ssh_keys]` entry, reading the table from
/// state.toml as it is now, so a hand edit made while Files runs is kept.
pub fn update_ssh_key(dir: &DataDir, name: &str, value: Option<&str>) -> Result<(), EditError> {
    let (state, _) = State::load(dir);
    let mut keys = state.ssh_keys;
    match value {
        Some(value) => {
            keys.insert(name.to_owned(), value.to_owned());
        }
        None => {
            keys.remove(name);
        }
    }
    save_ssh_keys(dir, &keys)
}

/// Sets (or, with None, removes) the key accepted for one `[link_hosts]` address, reading
/// the table as it is now, so a hand edit made while Files runs is kept.
pub fn update_link_host(dir: &DataDir, address: &str, key: Option<&str>) -> Result<(), EditError> {
    #[derive(Serialize)]
    struct Hosts<'a> {
        link_hosts: &'a std::collections::BTreeMap<String, String>,
    }
    let (state, _) = State::load(dir);
    let mut hosts = state.link_hosts;
    match key {
        Some(key) => {
            hosts.insert(address.to_owned(), key.to_owned());
        }
        None => {
            hosts.remove(address);
        }
    }
    save_keys(dir, &Hosts { link_hosts: &hosts }, &["link_hosts"])
}

/// Saves `[flags]` and keeps the rest of `state.toml`.
pub fn save_flags(dir: &DataDir, flags: &Flags) -> Result<(), EditError> {
    #[derive(Serialize)]
    struct FlagsDoc<'a> {
        flags: &'a Flags,
    }
    save_keys(dir, &FlagsDoc { flags }, &["flags"])
}

/// Saves `[captures]` and keeps the rest of `state.toml`.
pub fn save_captures(dir: &DataDir, captures: &CapturesState) -> Result<(), EditError> {
    #[derive(Serialize)]
    struct CapturesDoc<'a> {
        captures: &'a CapturesState,
    }
    save_keys(dir, &CapturesDoc { captures }, &["captures"])
}

/// Saves `[editor]` (its tabs and folder pane) and keeps the rest of `state.toml`.
pub fn save_editor(dir: &DataDir, editor: &EditorState) -> Result<(), EditError> {
    #[derive(Serialize)]
    struct EditorDoc<'a> {
        editor: &'a EditorState,
    }
    save_keys(dir, &EditorDoc { editor }, &["editor"])
}

/// Saves `[[link.peer]]`, the PCs allowed to see and drive this one, and keeps the rest of
/// `state.toml`; none leaves no `[link]` behind.
pub fn save_link_peers(dir: &DataDir, peers: &[LinkPeerState]) -> Result<(), EditError> {
    #[derive(Serialize)]
    struct Peers<'a> {
        peer: &'a [LinkPeerState],
    }
    #[derive(Serialize)]
    struct LinkDoc<'a> {
        #[serde(skip_serializing_if = "Option::is_none")]
        link: Option<Peers<'a>>,
    }
    let doc = LinkDoc {
        link: (!peers.is_empty()).then_some(Peers { peer: peers }),
    };
    save_keys(dir, &doc, &["link"])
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
    fn a_new_tab_shows_name_size_type_and_modified() {
        // Attr is off by default (the owner's choice); the Columns menu still has it.
        assert_eq!(
            TabState::default().columns,
            ["name", "size", "type", "modified"]
        );
    }

    #[test]
    fn state_layout_uses_design_key_names() {
        let state = State {
            windows: vec![SavedWindow {
                tabs: vec![WindowTabState {
                    frame: FrameState::default(),
                    panes: vec![PaneState::at(r"C:\Users\u")],
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        let text = toml::to_string(&state).unwrap();
        for k in [
            "[[window]]",
            "maximized =",
            "[[window.tab]]",
            "split =",
            "[[window.tab.pane]]",
            "[[window.tab.pane.tab]]",
            "place =",
            "folders_first =",
        ] {
            assert!(text.contains(k), "{k} is missing from:\n{text}");
        }
    }

    fn layout_at(left: &str, right: &str) -> WindowTabState {
        WindowTabState {
            frame: FrameState {
                source: 1,
                split: 0.3,
                tree: false,
            },
            panes: vec![PaneState::at(left), PaneState::at(right)],
        }
    }

    #[test]
    fn save_then_restore_reproduces_layout() {
        let dir = tempfile::tempdir().unwrap();
        let data = DataDir::at(dir.path().to_path_buf());
        let mut work = layout_at(r"C:\src", r"D:\notes");
        work.panes[0].tabs.push(TabState {
            place: r"C:\src\app".to_owned(),
            view: "tiles".to_owned(),
            ..TabState::default()
        });
        work.panes[0].active = 1;
        save_workspace(&data, "work", &work).unwrap();
        // A window saved since keeps the workspace, and the workspace keeps it.
        save_windows(&data, &[SavedWindow::default()]).unwrap();
        let (state, problem) = State::load(&data);
        assert_eq!(problem, None);
        assert_eq!(state.windows.len(), 1);
        assert_eq!(
            state.workspaces,
            vec![WorkspaceState {
                name: "work".to_owned(),
                layout: work.clone(),
            }]
        );
        let text = std::fs::read_to_string(data.state()).unwrap();
        assert!(text.contains("[[workspace]]"), "{text}");
        assert!(text.contains("name = \"work\""), "{text}");
        // Saving under a name that's taken (in any case) replaces that one.
        let other = layout_at(r"E:\", r"F:\");
        save_workspace(&data, "WORK", &other).unwrap();
        let (state, _) = State::load(&data);
        assert_eq!(state.workspaces.len(), 1);
        assert_eq!(state.workspaces[0].name, "WORK");
        assert_eq!(state.workspaces[0].layout, other);
    }

    #[test]
    fn deleting_one_keeps_others() {
        let dir = tempfile::tempdir().unwrap();
        let data = DataDir::at(dir.path().to_path_buf());
        for name in ["work", "home", "photos"] {
            save_workspace(&data, name, &layout_at(r"C:\", name)).unwrap();
        }
        delete_workspace(&data, "Home").unwrap();
        let (state, _) = State::load(&data);
        let names: Vec<&str> = state.workspaces.iter().map(|w| w.name.as_str()).collect();
        assert_eq!(names, ["work", "photos"]);
        assert_eq!(state.workspaces[1].layout, layout_at(r"C:\", "photos"));
        // Deleting the last leaves no [[workspace]] behind; a name not kept changes nothing.
        delete_workspace(&data, "nothing").unwrap();
        delete_workspace(&data, "work").unwrap();
        delete_workspace(&data, "photos").unwrap();
        let text = std::fs::read_to_string(data.state()).unwrap();
        assert!(!text.contains("workspace"), "{text}");
    }

    #[test]
    fn one_unreadable_workspace_costs_only_itself() {
        // 13A fix X28 (review B-M7): a hand edit left one entry that doesn't read. The
        // others still show, the problem names that one, and saving or deleting another
        // keeps it in the file as it was.
        let dir = tempfile::tempdir().unwrap();
        let data = DataDir::at(dir.path().to_path_buf());
        save_workspace(&data, "work", &layout_at(r"C:\", "work")).unwrap();
        let mut text = std::fs::read_to_string(data.state()).unwrap();
        text.push_str("\n[[workspace]]\nname = 5\n");
        std::fs::write(data.state(), &text).unwrap();

        let (state, problem) = State::load(&data);
        let names: Vec<&str> = state.workspaces.iter().map(|w| w.name.as_str()).collect();
        assert_eq!(names, ["work"]);
        let problem = problem.expect("the unreadable entry is named").to_string();
        assert!(problem.contains("[workspace 2]"), "{problem}");
        assert_eq!(unreadable_workspaces(&data), 1);

        save_workspace(&data, "home", &layout_at(r"D:\", "home")).unwrap();
        delete_workspace(&data, "work").unwrap();
        let text = std::fs::read_to_string(data.state()).unwrap();
        assert!(
            text.contains("name = 5"),
            "the unreadable entry is kept: {text}"
        );
        assert!(text.contains("name = \"home\""), "{text}");
        assert!(!text.contains("name = \"work\""), "{text}");
        let (state, _) = State::load(&data);
        let names: Vec<&str> = state.workspaces.iter().map(|w| w.name.as_str()).collect();
        assert_eq!(names, ["home"]);
    }
}
