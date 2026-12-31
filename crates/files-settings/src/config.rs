use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

/// `config.toml`: your preferences (DESIGN 8.2). Every field has a default, so a
/// missing key or section never fails; later slices add their sections here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(default)]
pub struct Config {
    pub version: u32,
    pub look: LookConfig,
    pub folders: FoldersConfig,
    pub window: WindowConfig,
    pub tree: TreeConfig,
    pub new_menu: NewMenuConfig,
    pub undo: UndoConfig,
    pub deleting: DeletingConfig,
    pub copying: CopyingConfig,
    pub pasted_pictures: PastedPicturesConfig,
    pub context_menu: ContextMenuConfig,
    pub admin: AdminConfig,
    pub captures: CapturesConfig,
    pub explorer: ExplorerConfig,
    pub updates: UpdatesConfig,
    pub thumbs: ThumbsConfig,
    pub pictures: PicturesConfig,
    pub viewer: ViewerConfig,
    pub books: BooksConfig,
    pub sizes: SizesConfig,
    pub git: GitConfig,
    pub search: SearchConfig,
    pub cache: CacheConfig,
    pub net: NetConfig,
    pub editor: EditorConfig,
    pub terminal: TerminalConfig,
    pub link: LinkConfig,
    pub blank: BlankConfig,
    pub awake: AwakeConfig,
    /// `[[favourite]]` entries, in the order shown.
    #[serde(rename = "favourite")]
    pub favourites: Vec<Favourite>,
    /// `[[connection]]` entries as written; files-net judges them (DESIGN 8.2).
    #[serde(rename = "connection")]
    pub connections: Vec<ConnectionConfig>,
    /// In file order: when two lines claim one key, the first wins (DESIGN 7.6).
    pub keys: IndexMap<String, KeyBinding>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: 1,
            look: LookConfig::default(),
            folders: FoldersConfig::default(),
            window: WindowConfig::default(),
            tree: TreeConfig::default(),
            new_menu: NewMenuConfig::default(),
            undo: UndoConfig::default(),
            deleting: DeletingConfig::default(),
            copying: CopyingConfig::default(),
            pasted_pictures: PastedPicturesConfig::default(),
            context_menu: ContextMenuConfig::default(),
            admin: AdminConfig::default(),
            captures: CapturesConfig::default(),
            explorer: ExplorerConfig::default(),
            updates: UpdatesConfig::default(),
            thumbs: ThumbsConfig::default(),
            pictures: PicturesConfig::default(),
            viewer: ViewerConfig::default(),
            books: BooksConfig::default(),
            sizes: SizesConfig::default(),
            git: GitConfig::default(),
            search: SearchConfig::default(),
            cache: CacheConfig::default(),
            net: NetConfig::default(),
            editor: EditorConfig::default(),
            terminal: TerminalConfig::default(),
            link: LinkConfig::default(),
            blank: BlankConfig::default(),
            awake: AwakeConfig::default(),
            favourites: Vec::new(),
            connections: Vec::new(),
            keys: IndexMap::new(),
        }
    }
}

/// The frame rates a recording may be capped at (DESIGN D-34).
pub const MAX_FPS: [u32; 5] = [30, 60, 120, 144, 240];

/// The longest keep-awake window, in hours: a week.
pub const AWAKE_MOST_HOURS: u32 = 168;

/// `[link]`: one PC seeing and driving another (DESIGN 8.2, FR-17).
#[derive(
    Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type, schemars::JsonSchema,
)]
#[serde(default)]
pub struct LinkConfig {
    /// Server mode: other PCs may ask to see and drive this one.
    pub serve: bool,
    /// The relay that reaches PCs outside the LAN: a `wss://` (or `ws://`) address, empty
    /// for none (Q-3).
    #[serde(deserialize_with = "a_relay_address")]
    #[specta(type = String)]
    #[schemars(extend("pattern" = r"^(?:[wW][sS][sS]?://\S+)?$"))]
    pub relay: String,
    /// The viewer's keyboard and mouse drive this PC; off, the viewer only sees.
    pub take_over: bool,
    /// The viewer's pointer shows as a second cursor instead of moving this one's.
    pub second: bool,
    /// The viewer may draw marks on this screen for a moment.
    pub mark: bool,
}

/// Empty, or `wss://` / `ws://` and a host.
fn a_relay_address<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let relay = String::deserialize(d)?;
    let lower = relay.to_ascii_lowercase();
    let host = lower
        .strip_prefix("wss://")
        .or_else(|| lower.strip_prefix("ws://"));
    let is_address = host.is_some_and(|h| !h.is_empty() && !h.contains(char::is_whitespace));
    if relay.is_empty() || is_address {
        Ok(relay)
    } else {
        Err(serde::de::Error::custom(
            "the relay is a wss:// address (ws:// on your own network), or empty",
        ))
    }
}

/// `[blank]`: this PC's screen while someone views it (DESIGN 8.2).
#[derive(
    Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type, schemars::JsonSchema,
)]
#[serde(default)]
pub struct BlankConfig {
    /// "Blank while someone is viewing": this PC's screens go black; the viewer still
    /// sees the desktop.
    pub while_viewing: bool,
    /// "Also ignore this PC's keyboard and mouse" while blanked.
    pub ignore_input: bool,
}

/// `[awake]`: keeping this PC awake (DESIGN 8.2).
#[derive(
    Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type, schemars::JsonSchema,
)]
#[serde(default)]
pub struct AwakeConfig {
    /// How long the tray's Keep awake lasts, 1 to 168 hours; 0: until turned off.
    #[serde(deserialize_with = "at_most_a_week")]
    #[specta(type = u32)]
    #[schemars(range(max = 168))]
    pub hours: u32,
    /// Kept awake while server mode is on.
    pub with_server: bool,
}

fn at_most_a_week<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    let hours = u32::deserialize(d)?;
    if hours <= AWAKE_MOST_HOURS {
        Ok(hours)
    } else {
        Err(serde::de::Error::custom(
            "keep awake lasts 0 (until turned off) to 168 hours",
        ))
    }
}

/// A `[[connection]]` entry as written (DESIGN 8.2): a remote place kept by name. Nothing
/// is judged as it's read; an entry or option that breaks the rules is left out when
/// Files connects.
#[derive(
    Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type, schemars::JsonSchema,
)]
#[serde(default)]
pub struct ConnectionConfig {
    pub id: String,
    /// `ssh`, `smb`, `webdav` or `link`.
    pub kind: String,
    pub name: String,
    pub host: String,
    pub user: String,
    pub port: Option<u16>,
    pub path: Option<String>,
    pub options: std::collections::BTreeMap<String, String>,
}

/// `[terminal]`: the embedded terminal (DESIGN 8.2, 7.8).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(default)]
pub struct TerminalConfig {
    /// The shell a new terminal runs: `auto` (the first found of pwsh, powershell and
    /// cmd), `pwsh`, `powershell` or `cmd`.
    pub shell: TerminalShell,
    /// The shell's full path when it isn't on PATH; empty means "From PATH".
    pub program: String,
    /// Text size in px (Ctrl+wheel changes it, Ctrl+0 sets it back).
    pub size: u32,
    /// Close the terminal when its shell exits.
    pub close: bool,
    /// The shell's history: `person`, `off`, or a full path.
    #[serde(deserialize_with = "a_history_setting")]
    #[specta(type = String)]
    #[schemars(extend("pattern" = r"^(?:person|off|[A-Za-z]:[\\/].*|\\\\.*)$"))]
    pub history: String,
    /// The pane follows the folder marks (OSC 7, OSC 9;9) other shells' prompts print, for
    /// a shell without Files' script (B-33); they only ever move the pane. Off unless
    /// asked: any program's output can print a mark.
    pub marks: bool,
}

fn a_history_setting<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let history = String::deserialize(d)?;
    if history == "person" || history == "off" || std::path::Path::new(&history).is_absolute() {
        Ok(history)
    } else {
        Err(serde::de::Error::custom(
            "terminal history is person, off or a full path",
        ))
    }
}

impl Default for TerminalConfig {
    fn default() -> Self {
        Self {
            shell: TerminalShell::Auto,
            program: String::new(),
            size: 14,
            close: true,
            history: "person".to_owned(),
            marks: false,
        }
    }
}

/// Which shell a new terminal runs: `auto` is the first found of pwsh, powershell, cmd.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    Serialize,
    Deserialize,
    specta::Type,
    schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum TerminalShell {
    #[default]
    Auto,
    Pwsh,
    Powershell,
    Cmd,
}

/// `[captures]`: the resident helper and screen captures (DESIGN 8.2, FR-16, D-34).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(default)]
pub struct CapturesConfig {
    /// The helper takes the capture keys (PrtSc and the rest).
    pub keys: bool,
    /// Windows starts the resident helper (the tray icon, the hotkeys) at sign-in.
    pub at_login: bool,
    /// Win+Shift+S snips; also turns off Win+S, Windows search.
    pub snip: bool,
    /// A finished recording goes on the clipboard as a file.
    pub copy_recordings: bool,
    /// ffmpeg, only for formats Windows can't handle (B-10); empty: none.
    pub ffmpeg: String,
    /// A GIF recording's frame rate (at most 50).
    pub gif_fps: u32,
    /// A GIF over this many MB offers an MP4 instead.
    pub gif_offer_mb: u32,
    /// Recordings take the screen's refresh rate up to this (D-34).
    #[serde(deserialize_with = "one_of_the_max_fps")]
    #[specta(type = u32)]
    #[schemars(extend("enum" = [30, 60, 120, 144, 240]))]
    pub max_fps: u32,
    /// The recording follows the clicked window and ends when it closes.
    pub follow_window: bool,
    /// "Record 1280x720 here": the size preset, `<width>x<height>`.
    pub size: String,
    /// System sound and the microphone as two tracks.
    pub audio_two_tracks: bool,
    /// Minutes kept awake after a recording; 0: only while recording.
    pub keep_awake: u32,
    /// Where captures go; empty: Captures in the Pictures folder.
    pub folder: String,
    /// A capture of a screen showing HDR is taken in 16-bit colour and tone-mapped to SDR
    /// as it looks (B-36). Off: Windows' own conversion, as Files 1.0 took it.
    pub hdr_tonemap: bool,
}

impl Default for CapturesConfig {
    fn default() -> Self {
        Self {
            keys: true,
            at_login: true,
            snip: false,
            copy_recordings: true,
            ffmpeg: String::new(),
            gif_fps: 15,
            gif_offer_mb: 8,
            max_fps: 60,
            follow_window: false,
            size: "1280x720".into(),
            audio_two_tracks: false,
            keep_awake: 0,
            folder: String::new(),
            hdr_tonemap: true,
        }
    }
}

fn one_of_the_max_fps<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    let fps = u32::deserialize(d)?;
    if MAX_FPS.contains(&fps) {
        Ok(fps)
    } else {
        Err(serde::de::Error::custom(
            "max_fps is 30, 60, 120, 144 or 240",
        ))
    }
}

/// `[explorer]`: Explorer takeover (DESIGN 8.2, FR-1, B-4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(default)]
pub struct ExplorerConfig {
    /// Folders open in Files.
    pub folders: bool,
    /// What Win+E opens: `explorer` or `files`.
    pub win_e_opens: WinEOpens,
    /// The folder Win+E opens in Files: `home`, or a full path.
    pub win_e_folder: String,
    /// The tray holds Win+E itself: instant, with no new process.
    pub tray_holds_win_e: bool,
}

impl Default for ExplorerConfig {
    fn default() -> Self {
        Self {
            folders: false,
            win_e_opens: WinEOpens::Explorer,
            win_e_folder: "home".into(),
            tray_holds_win_e: false,
        }
    }
}

/// What Win+E opens.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum WinEOpens {
    Explorer,
    Files,
}

/// `[updates]`: automatic updates (DESIGN 8.2, B-2, D-32). The update public key is built
/// into the app, never set here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(default)]
pub struct UpdatesConfig {
    /// How often Files looks for a new version: `daily`, `weekly` or `off`.
    pub check: UpdateCheck,
    /// Empty: the official latest.json on GitHub Releases. Set only for testing.
    pub feed: String,
}

impl Default for UpdatesConfig {
    fn default() -> Self {
        Self {
            check: UpdateCheck::Daily,
            feed: String::new(),
        }
    }
}

/// `[thumbs]`: Files' own thumbnail cache, `cache\thumbs.db` (DESIGN 8.5, NFR-16).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(default)]
pub struct ThumbsConfig {
    /// The cache's cap in GiB; past it the least recently used thumbnails go. 0 keeps none.
    pub max_cache_gib: u32,
}

impl Default for ThumbsConfig {
    fn default() -> Self {
        Self { max_cache_gib: 1 }
    }
}

/// `[pictures]` (DESIGN 8.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(default)]
pub struct PicturesConfig {
    /// Opening a picture in a pane shows it in Files' viewer, not Windows' app.
    pub open_in_viewer: bool,
}

impl Default for PicturesConfig {
    fn default() -> Self {
        Self {
            open_in_viewer: true,
        }
    }
}

/// `[viewer]`: the image viewer and the readers (DESIGN 8.2, FR-11, FR-12, FR-13).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(default)]
pub struct ViewerConfig {
    /// The thumbnail strip's pictures, in pixels.
    pub strip_size: u32,
    /// Rows of pictures in the thumbnail strip.
    pub strip_rows: u32,
    /// A new picture keeps the zoom and position (`K`), until toggled.
    pub keep_zoom: bool,
    /// The PDF reader's contents sidebar is open (`F4`).
    pub pdf_toc: bool,
    /// The contents show the whole bookmark tree open, not just its top.
    pub pdf_toc_full: bool,
    /// The contents sidebar's width, in pixels.
    pub pdf_toc_width: u32,
    /// Pages to a row in the PDF reader: 1 to 5 (the reader clamps a hand edit).
    pub pdf_columns: u32,
    /// Page 1 alone on the first row, so spreads pair as in a printed book (`B`).
    pub pdf_cover: bool,
    /// Ink's colour, as `#rrggbb`.
    pub ink_color: String,
    /// Ink's line width, in points.
    pub ink_width: f64,
    /// How a book flows: `paginated`, or `scrolled` as one long page (`S`).
    pub book_flow: BookFlow,
    /// Columns of a paginated book: 1 or 2.
    pub book_columns: u32,
}

impl Default for ViewerConfig {
    fn default() -> Self {
        Self {
            strip_size: 96,
            strip_rows: 1,
            keep_zoom: false,
            pdf_toc: false,
            pdf_toc_full: false,
            pdf_toc_width: 280,
            pdf_columns: 1,
            pdf_cover: false,
            ink_color: "#e5484d".to_owned(),
            ink_width: 2.0,
            book_flow: BookFlow::Paginated,
            book_columns: 1,
        }
    }
}

/// `[books]`: the books folder and server, and the reading settings (DESIGN 8.2, FR-13,
/// Part II "Books reading settings"). The reader keeps each number in its range and step and each choice among its
/// own (the catalog in apps/desktop's books settings-model.ts); unknown keys are kept.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(default)]
pub struct BooksConfig {
    /// Where the Books shelf reads; empty is Files' own, `<data folder>\books`.
    pub folder: String,
    /// The books' server (Q-4): not set up yet.
    pub server: String,
    /// `book`, `serif` or `sans`.
    pub font: String,
    /// `book` or `cascadia`.
    pub mono: String,
    /// Text size, 50 to 300 %.
    pub size: u32,
    /// Text weight, 100 to 900; 400 is regular.
    pub weight: u32,
    /// The smallest text, in pixels; 0 is none.
    pub min_size: u32,
    /// Line height, as a multiple of the text size.
    pub line_height: f64,
    /// Space between paragraphs, in em.
    pub paragraph: f64,
    /// First-line indent, in em.
    pub indent: f64,
    /// Word spacing, in em.
    pub word_spacing: f64,
    /// Letter spacing, in em.
    pub letter_spacing: f64,
    /// Top and bottom margins, in pixels.
    pub margin: u32,
    /// Side margins, in % of the page's width.
    pub gap: u32,
    /// Line length, in characters.
    pub measure: u32,
    /// `book`, `justify` or `left`.
    pub align: String,
    /// Hyphenate words at the ends of lines.
    pub hyphenate: bool,
    /// The chapter's title above the page.
    pub chapter_title: bool,
    /// Where you are in the chapter, below the page.
    pub page_progress: bool,
    /// A line along the bottom showing how far through the book you are.
    pub progress_line: bool,
    /// `files`, `light`, `sepia`, `dark` or `custom` ("Your own").
    pub theme: String,
    /// Your own theme's text colour, as `#rrggbb`.
    pub text_color: String,
    /// Your own theme's page colour, as `#rrggbb`.
    pub page_color: String,
    /// `keep`, `fit` or `replace`.
    pub book_colors: String,
    /// Pictures shown inverted, for a dark theme.
    pub invert_pictures: bool,
    /// `keep` or `override`.
    pub styles: String,
}

impl Default for BooksConfig {
    fn default() -> Self {
        Self {
            folder: String::new(),
            server: String::new(),
            font: "book".to_owned(),
            mono: "book".to_owned(),
            size: 100,
            weight: 400,
            min_size: 0,
            line_height: 1.5,
            paragraph: 1.0,
            indent: 1.5,
            word_spacing: 0.0,
            letter_spacing: 0.0,
            margin: 48,
            gap: 6,
            measure: 72,
            align: "book".to_owned(),
            hyphenate: true,
            chapter_title: true,
            page_progress: true,
            progress_line: true,
            theme: "files".to_owned(),
            text_color: "#1b1b1b".to_owned(),
            page_color: "#fdfcf8".to_owned(),
            book_colors: "keep".to_owned(),
            invert_pictures: false,
            styles: "keep".to_owned(),
        }
    }
}

/// How a book flows: page by page, or one long scroll (`S`).
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    Serialize,
    Deserialize,
    specta::Type,
    schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum BookFlow {
    #[default]
    Paginated,
    Scrolled,
}

/// `[sizes]`: folder sizes (DESIGN 8.2, FR-8, B-34).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(default)]
pub struct SizesConfig {
    /// `sizes.always-on`: folders on this PC's own disks show their sizes as they list.
    pub always_on: bool,
    /// A walk reads folders this many levels deep at most (1 to 64).
    #[schemars(range(min = 1, max = 64))]
    pub max_depth: u32,
    /// A walk stops after this many entries (1,000 to 5,000,000: each entry it keeps
    /// takes memory, about 1 GB at 5 million).
    #[specta(type = u32)]
    #[schemars(range(min = 1000, max = 5_000_000))]
    pub max_entries: u64,
}

/// The most entries a walk may count (13A fix X19): each one kept in a folder's tree takes
/// about 130 to 220 bytes, so 5 million stay near 1 GB.
pub const SIZES_MAX_ENTRIES: u64 = 5_000_000;

impl Default for SizesConfig {
    fn default() -> Self {
        Self {
            always_on: false,
            max_depth: 16,
            max_entries: 100_000,
        }
    }
}

/// `[git]`: git state in the listings and the status line (DESIGN Part II, FR-22).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(default)]
pub struct GitConfig {
    /// `git.show`: badges, the Git column's state and the branch in the status line.
    pub show: bool,
    /// `git.clean`: also mark files and folders git tracks with nothing changed.
    pub clean: bool,
}

impl Default for GitConfig {
    fn default() -> Self {
        Self {
            show: true,
            clean: false,
        }
    }
}

/// `[search]`: name and content search (DESIGN Part II "Search").
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(default)]
pub struct SearchConfig {
    /// `search.everything`: whole-PC name searches ask Everything when it runs.
    pub everything: bool,
    /// `search.follow`: the other pane follows the result under the cursor.
    pub follow: bool,
    /// `search.by_folder`: results are grouped by the folder they're in.
    pub by_folder: bool,
}

impl Default for SearchConfig {
    fn default() -> Self {
        Self {
            everything: true,
            follow: false,
            by_folder: false,
        }
    }
}

/// `[cache]`: the offline cache of remote listings and files (DESIGN 8.2, Part II
/// "Settings catalog"). Ranges are kept where the values are used.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(default)]
pub struct CacheConfig {
    /// "Cache files that jobs download - for copies, archives and searches".
    pub jobs_keep: bool,
    /// How often the cache is cleaned up, 5 to 86,400 seconds.
    pub look_seconds: u32,
    /// "Keep unused remote files for", in days; 0 for no limit.
    pub max_age_days: u32,
    /// The most a server's cached files may take, in GiB.
    pub max_size_gib: u32,
    /// The free space cleanup leaves on the disk, in GiB.
    pub min_free_gib: u32,
    /// "Trust a listing for": a pane opens a listing this young without asking the server
    /// first; 0 always asks.
    pub trust_listing_seconds: u32,
}

impl Default for CacheConfig {
    fn default() -> Self {
        Self {
            jobs_keep: false,
            look_seconds: 300,
            max_age_days: 30,
            max_size_gib: 10,
            min_free_gib: 5,
            trust_listing_seconds: 60,
        }
    }
}

/// `[editor]`: the text editor (DESIGN 8.2; every key and range: Part II "Editor
/// settings"). Values out of range are clamped where they are used.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(default)]
pub struct EditorConfig {
    /// Indent with spaces (`expandtab`/`et`).
    pub expandtab: bool,
    /// Spaces per indent (`shiftwidth`/`sw`), 1 to 16.
    pub shiftwidth: u32,
    /// A tab's width (`tabstop`/`ts`), 1 to 16.
    pub tabstop: u32,
    /// Spaces a Tab inserts in vim (`softtabstop`); 0 uses `tabstop`.
    pub softtabstop: u32,
    /// Find a file's indent when it opens.
    pub detect_indent: bool,
    /// Line numbers.
    pub number: bool,
    /// Line numbers counted from the cursor's line.
    pub relativenumber: bool,
    /// The cursor's line is marked.
    pub cursorline: bool,
    /// Wrap lines (`Alt+Z`).
    pub wrap: bool,
    /// Wrap Markdown.
    pub wrap_prose: bool,
    /// Show tabs and trailing spaces, drawn as `listchars` says.
    pub list: bool,
    /// How tabs and trailing spaces show (`listchars`).
    pub listchars: String,
    /// Search ignores upper and lower case.
    pub ignorecase: bool,
    /// Search heeds case when what you search for has capitals.
    pub smartcase: bool,
    /// The minimap (`Alt+M`).
    pub minimap: bool,
    /// Pictures found in JSON's base64 are drawn.
    pub pictures: bool,
    /// Text size in px, 8 to 32 (`Ctrl+=`, `Ctrl+-`, `Ctrl+0`).
    pub text_size: u32,
    /// The editor's font: `system`, or a font's name.
    pub font: String,
    /// Vim keys.
    pub vim: bool,
    /// One character.
    pub leader: String,
    /// Your vimrc's path; lines Files can't do are listed, not ignored silently.
    pub vimrc: String,
    /// Enter on a text file in a pane opens it in Files' editor.
    pub enter: bool,
    /// Files up to this many MB (8 to 1024) are edited; bigger ones open read-only.
    pub bound: u32,
    /// Spaces and tabs at the ends of lines go as a file is saved.
    pub trim_on_save: bool,
    /// A saved file ends with a line break.
    pub final_newline: bool,
    /// A new file's line ends: `LF` or `CRLF`.
    pub new_eol: String,
    /// The byte view inserts into files up to this many GiB (1 to 4096).
    pub bytes_copy: u32,
    /// Bytes a row: 8, 16, 24, 32 or "fit".
    pub byteswidth: BytesWidth,
    /// Bytes grouped by 1, 2, 4 or 8.
    pub bytesgroup: u32,
    /// `hex` or `decimal`.
    pub bytesoffset: String,
    /// The side column: `ascii`, `latin1`, `utf8`, `utf16le` or `utf16be`.
    pub bytestext: String,
    /// The byte view writes hex in capitals.
    pub bytesupper: bool,
    /// The byte view colours bytes by kind.
    pub bytescolours: bool,
    /// `;`-separated `.desc` files the inspector decodes protobuf with.
    pub protobuf_descriptors: String,
}

impl Default for EditorConfig {
    fn default() -> Self {
        Self {
            expandtab: true,
            shiftwidth: 4,
            tabstop: 4,
            softtabstop: 0,
            detect_indent: true,
            number: true,
            relativenumber: false,
            cursorline: true,
            wrap: false,
            wrap_prose: true,
            list: true,
            listchars: "tab:→ ,trail:·".to_owned(),
            ignorecase: false,
            smartcase: true,
            minimap: true,
            pictures: true,
            text_size: 13,
            font: "system".to_owned(),
            vim: true,
            leader: ",".to_owned(),
            vimrc: String::new(),
            enter: true,
            bound: 64,
            trim_on_save: false,
            final_newline: false,
            new_eol: "LF".to_owned(),
            bytes_copy: 64,
            byteswidth: BytesWidth::Count(16),
            bytesgroup: 1,
            bytesoffset: "hex".to_owned(),
            bytestext: "ascii".to_owned(),
            bytesupper: false,
            bytescolours: true,
            protobuf_descriptors: String::new(),
        }
    }
}

/// `[net]`: remote places (DESIGN 8.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(default)]
pub struct NetConfig {
    /// `net.cache`: remote listings are kept, so a pane opens with the last one.
    pub cache: bool,
    /// SFTP folders are listed with one `find` command over SSH, falling back to SFTP's
    /// own listing where the server won't run it (B-31). Off: it runs a program on the
    /// server, which is the server's owner's to allow.
    pub find: bool,
    /// SSH sign-ins also try the keys PuTTY's Pageant holds, after the Windows OpenSSH
    /// agent's (B-32). Off: Pageant offers every key it holds to every server.
    pub pageant: bool,
}

impl Default for NetConfig {
    fn default() -> Self {
        Self {
            cache: true,
            find: false,
            pageant: false,
        }
    }
}

/// `byteswidth`: a number of bytes a row, or a word (`"fit"`: as many as the window shows).
#[derive(
    Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type, schemars::JsonSchema,
)]
#[serde(untagged)]
pub enum BytesWidth {
    Count(u32),
    Word(String),
}

/// How often Files looks for a new version.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum UpdateCheck {
    Daily,
    Weekly,
    Off,
}

/// `[context_menu]`: Windows menu entries pinned into Files' row menu (DESIGN 8.2, B-9).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(default)]
pub struct ContextMenuConfig {
    /// A pinned entry slower than this is reported, not silently dropped.
    pub timeout_ms: u32,
    /// Windows menu entries pinned into Files' row menu, each by its verb and the title it
    /// shows; "Add from the system's menu..." adds them.
    pub pinned: Vec<PinnedEntry>,
}

impl Default for ContextMenuConfig {
    fn default() -> Self {
        Self {
            timeout_ms: 500,
            pinned: Vec::new(),
        }
    }
}

/// `[[context_menu.pinned]]`: a Windows menu entry by its verb, and the title it shows.
#[derive(
    Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type, schemars::JsonSchema,
)]
pub struct PinnedEntry {
    pub verb: String,
    pub title: String,
}

/// `[pasted_pictures]`: a picture pasted into a folder becomes a file (DESIGN 8.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(default)]
pub struct PastedPicturesConfig {
    /// What a pasted picture is written as: `png` or `jpg`.
    pub format: PictureType,
    /// Its name before the extension; %Y %y %m %d %H %M %S are the date and time.
    pub name: String,
}

impl Default for PastedPicturesConfig {
    fn default() -> Self {
        Self {
            format: PictureType::Png,
            name: "Pasted %Y-%m-%d %H-%M-%S".to_owned(),
        }
    }
}

/// What a pasted picture is written as.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    Serialize,
    Deserialize,
    specta::Type,
    schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum PictureType {
    #[default]
    Png,
    Jpg,
}

/// `[deleting]`: whether Del asks first (DESIGN 8.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(default)]
pub struct DeletingConfig {
    /// "Ask before deleting to the recycle bin - permanent deletes always ask".
    pub confirm: bool,
}

impl Default for DeletingConfig {
    fn default() -> Self {
        Self { confirm: true }
    }
}

/// `[copying]`: "Links when copying between places" (DESIGN 8.2): `ask`, `copy` ("Copy
/// targets"), `make` ("Make links") or `skip`; another value reads as `ask` where used.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(default)]
pub struct CopyingConfig {
    /// Links when copying between places: `ask`, `copy` (copy what they lead to), `make`
    /// (make links) or `skip`.
    pub links: String,
}

impl Default for CopyingConfig {
    fn default() -> Self {
        Self {
            links: "ask".to_owned(),
        }
    }
}

/// How long admin mode may last, in minutes.
pub const ADMIN_MINUTES: [u32; 4] = [1, 5, 15, 30];

/// `[admin]`: how long admin mode lasts once on (DESIGN 8.2, §7.4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(default)]
pub struct AdminConfig {
    /// 1, 5, 15 or 30.
    #[serde(deserialize_with = "one_of_the_admin_minutes")]
    #[specta(type = u32)]
    #[schemars(extend("enum" = [1, 5, 15, 30]))]
    pub minutes: u32,
}

impl Default for AdminConfig {
    fn default() -> Self {
        Self { minutes: 5 }
    }
}

fn one_of_the_admin_minutes<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    let minutes = u32::deserialize(d)?;
    if ADMIN_MINUTES.contains(&minutes) {
        Ok(minutes)
    } else {
        Err(serde::de::Error::custom("admin minutes are 1, 5, 15 or 30"))
    }
}

/// `[undo]`: how much the undo journal keeps (DESIGN 8.2, B-8).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(default)]
pub struct UndoConfig {
    /// Undo steps older than this many days are forgotten.
    pub keep_days: u32,
    /// At most this many operations can be undone.
    pub max_ops: u32,
}

impl Default for UndoConfig {
    fn default() -> Self {
        Self {
            keep_days: 30,
            max_ops: 1000,
        }
    }
}

/// `[new_menu]`: the New submenu (DESIGN 8.2).
#[derive(
    Debug, Clone, Default, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema,
)]
#[serde(default)]
pub struct NewMenuConfig {
    /// The ShellNew extensions not shown, e.g. `[".bmp"]`.
    pub hidden: Vec<String>,
}

/// A favourite place: shown in the tree and the favourites bar.
#[derive(
    Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type, schemars::JsonSchema,
)]
pub struct Favourite {
    pub name: String,
    /// An address the panes accept; it may be gone by now.
    pub place: String,
}

/// `[window]` in config.toml (DESIGN 8.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(default)]
pub struct WindowConfig {
    /// The favourites bar.
    pub favourites: bool,
    /// The File buttons: Copy, Move, Rename, New Folder, Delete, Properties.
    pub buttons: bool,
    /// Closing the last window leaves Files running in the tray.
    pub close_to_tray: bool,
    /// How long a notice stays, 0.5 to 30 seconds.
    pub notice_seconds: f64,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            favourites: true,
            buttons: true,
            close_to_tray: true,
            notice_seconds: 4.0,
        }
    }
}

/// `[folders]`: what the panes list and how (DESIGN 8.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(default)]
pub struct FoldersConfig {
    /// Hidden entries: the hidden attribute, and names starting with a dot. Ctrl+H
    /// toggles this and `system` together.
    pub hidden: bool,
    /// Entries with the system attribute, such as desktop.ini.
    pub system: bool,
    /// An orange line on the row of the other pane's folder.
    pub other_pane: bool,
    /// 1024 (KB of 1,024 bytes) or 1000 (kB of 1,000).
    pub sizes: u32,
    /// Dates: `relative` (Today, Yesterday, a weekday, then the date) or `date`.
    pub dates: DateStyle,
    /// A double click on empty space goes up a folder.
    pub up_on_double_click: bool,
    /// The preview panel shows kinds it can't read itself through the preview handlers
    /// Windows has for them (Office documents, fonts), run in Windows' own preview process
    /// (B-26).
    pub preview_handlers: bool,
}

impl Default for FoldersConfig {
    fn default() -> Self {
        Self {
            hidden: false,
            system: false,
            other_pane: true,
            sizes: 1024,
            dates: DateStyle::Relative,
            up_on_double_click: false,
            preview_handlers: false,
        }
    }
}

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    Serialize,
    Deserialize,
    specta::Type,
    schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum DateStyle {
    /// Today, Yesterday, a weekday, then the date.
    #[default]
    Relative,
    Date,
}

/// `[tree]`: the folder tree beside the panes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(default)]
pub struct TreeConfig {
    /// The folder tree opens to the active pane's folder as it changes.
    pub follow: bool,
    /// WSL's distros show under This PC (B-29); one is read, which starts WSL, only once
    /// you open it.
    pub wsl: bool,
}

impl Default for TreeConfig {
    fn default() -> Self {
        Self {
            follow: true,
            wsl: true,
        }
    }
}

/// `[look]`: how Files looks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(default)]
pub struct LookConfig {
    /// `dark`, `light`, or `system` to follow Windows' own apps.
    pub theme: Theme,
    /// How big everything shows; 1.0 is as Windows scales it (`Ctrl+Shift+=`,
    /// `Ctrl+Shift+-`, `Ctrl+Shift+0`).
    pub scale: f64,
    /// The window's material: `mica`, `mica-alt`, `acrylic`, `blur` or `none`.
    pub material: Material,
}

impl Default for LookConfig {
    fn default() -> Self {
        Self {
            theme: Theme::Dark,
            scale: 1.0,
            material: Material::Mica,
        }
    }
}

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    Serialize,
    Deserialize,
    specta::Type,
    schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Dark,
    Light,
    System,
}

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    Serialize,
    Deserialize,
    specta::Type,
    schemars::JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub enum Material {
    #[default]
    Mica,
    MicaAlt,
    Acrylic,
    Blur,
    None,
}

/// A `[keys]` line (DESIGN 7.6): a string adds beside the command's default keys,
/// an array replaces them, and `[]` unbinds the command.
#[derive(
    Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type, schemars::JsonSchema,
)]
#[serde(untagged)]
pub enum KeyBinding {
    Add(String),
    Replace(Vec<String>),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_folders_are_listed_with_find_only_when_asked() {
        // B-31: running a command on someone's server is theirs to allow.
        assert!(!Config::default().net.find);
        let config: Config = toml::from_str("[net]\nfind = true\n").unwrap();
        assert!(config.net.find);
        assert!(config.net.cache, "the rest of [net] keeps its defaults");
    }

    #[test]
    fn hdr_screens_are_tone_mapped_unless_told() {
        // 13A fix X32: 1.0's capture of an HDR screen is one setting away.
        assert!(Config::default().captures.hdr_tonemap);
        let config: Config = toml::from_str("[captures]\nhdr_tonemap = false\n").unwrap();
        assert!(!config.captures.hdr_tonemap);
        assert!(
            config.captures.keys,
            "the rest of [captures] keeps its defaults"
        );
    }

    #[test]
    fn pageant_is_asked_only_when_allowed() {
        // 13A fix X11 (review A-I3): Pageant offers every key it holds to every server, so
        // it is the person's to turn on.
        assert!(!Config::default().net.pageant);
        let config: Config = toml::from_str("[net]\npageant = true\n").unwrap();
        assert!(config.net.pageant);
        assert!(config.net.cache, "the rest of [net] keeps its defaults");
    }

    #[test]
    fn terminals_follow_other_shells_folder_marks_only_when_asked() {
        // Ruling R2: any program's output can print a mark, and marks change what the pane
        // does for shells that already print them.
        assert!(!Config::default().terminal.marks);
        let config: Config = toml::from_str("[terminal]\nmarks = true\n").unwrap();
        assert!(config.terminal.marks);
    }

    #[test]
    fn the_tree_lists_wsl_distros_unless_told() {
        assert!(Config::default().tree.wsl);
        let config: Config = toml::from_str("[tree]\nwsl = false\n").unwrap();
        assert!(!config.tree.wsl);
        assert!(config.tree.follow, "the rest of [tree] keeps its defaults");
    }

    #[test]
    fn preview_handlers_wait_to_be_turned_on() {
        // B-26: other programs' code previews nothing until asked.
        assert!(!Config::default().folders.preview_handlers);
        let config: Config = toml::from_str("[folders]\npreview_handlers = true\n").unwrap();
        assert!(config.folders.preview_handlers);
        assert!(
            config.folders.other_pane,
            "the rest of [folders] keeps its defaults"
        );
    }

    #[test]
    fn the_remote_cache_keeps_design_defaults_unless_told() {
        let cache = Config::default().cache;
        assert!(!cache.jobs_keep);
        assert_eq!(
            (
                cache.look_seconds,
                cache.max_age_days,
                cache.max_size_gib,
                cache.min_free_gib,
                cache.trust_listing_seconds
            ),
            (300, 30, 10, 5, 60)
        );
        assert!(Config::default().net.cache);
        let config: Config =
            toml::from_str("[cache]\ntrust_listing_seconds = 0\n[net]\ncache = false\n").unwrap();
        assert_eq!(config.cache.trust_listing_seconds, 0);
        assert_eq!(config.cache.max_age_days, 30);
        assert!(!config.net.cache);
    }

    #[test]
    fn links_when_copying_ask_unless_told() {
        assert_eq!(Config::default().copying.links, "ask");
        let config: Config = toml::from_str("[copying]\nlinks = \"make\"\n").unwrap();
        assert_eq!(config.copying.links, "make");
    }

    #[test]
    fn connections_read_as_written_and_none_by_default() {
        assert!(Config::default().connections.is_empty());
        let text = r#"
[[connection]]
id = "home"
kind = "ssh"
name = "server.example.com"
host = "server.example.com"
user = "me"
port = 2222
options = { compression = "yes" }

[[connection]]
id = "dav"
kind = "webdav"
host = "https://dav.example.com/files"
"#;
        let config: Config = toml::from_str(text).unwrap();
        let home = &config.connections[0];
        assert_eq!(
            (home.id.as_str(), home.kind.as_str(), home.user.as_str()),
            ("home", "ssh", "me")
        );
        assert_eq!(home.port, Some(2222));
        assert_eq!(home.options["compression"], "yes");
        let dav = &config.connections[1];
        // What isn't written is blank: files-net's rules judge it.
        assert_eq!((dav.name.as_str(), dav.user.as_str()), ("", ""));
        assert_eq!((dav.port, dav.path.as_deref()), (None, None));
        assert!(dav.options.is_empty());
    }

    #[test]
    fn terminal_keys_have_designs_defaults_and_checks() {
        let terminal = Config::default().terminal;
        assert_eq!(terminal.shell, TerminalShell::Auto);
        assert_eq!(
            (terminal.program.as_str(), terminal.size, terminal.close),
            ("", 14, true)
        );
        assert_eq!(terminal.history, "person");
        let read = |text: &str| toml::from_str::<Config>(text).map(|c| c.terminal);
        let set = read("[terminal]\nshell = \"pwsh\"\nhistory = 'C:\\h\\history.txt'\n").unwrap();
        assert_eq!(set.shell, TerminalShell::Pwsh);
        assert_eq!(set.history, r"C:\h\history.txt");
        assert_eq!(
            read("[terminal]\nhistory = \"off\"\n").unwrap().history,
            "off"
        );
        // DESIGN 7.8's settings checks: four shells; history is person, off or a full path.
        assert!(read("[terminal]\nshell = \"bash\"\n").is_err());
        let relative = read("[terminal]\nhistory = \"history.txt\"\n").unwrap_err();
        assert!(
            relative.to_string().contains("person, off or a full path"),
            "{relative}"
        );
    }

    #[test]
    fn editor_keys_have_part_twos_defaults() {
        let editor = Config::default().editor;
        assert!(editor.expandtab && editor.detect_indent && editor.number && editor.vim);
        assert_eq!(
            (editor.shiftwidth, editor.tabstop, editor.softtabstop),
            (4, 4, 0)
        );
        assert_eq!(
            (editor.text_size, editor.bound, editor.bytes_copy),
            (13, 64, 64)
        );
        assert_eq!(
            (editor.leader.as_str(), editor.new_eol.as_str()),
            (",", "LF")
        );
        assert_eq!(editor.listchars, "tab:→ ,trail:·");
        assert_eq!(editor.byteswidth, BytesWidth::Count(16));
        assert!(!editor.wrap && editor.wrap_prose && editor.minimap && editor.pictures);
        let text = "[editor]\ntext_size = 15\nwrap = true\nbyteswidth = \"fit\"\n";
        let config: Config = toml::from_str(text).unwrap();
        assert_eq!(config.editor.text_size, 15);
        assert!(config.editor.wrap);
        assert_eq!(config.editor.byteswidth, BytesWidth::Word("fit".to_owned()));
        assert_eq!(config.editor.tabstop, 4);
    }

    #[test]
    fn search_uses_everything_but_neither_follows_nor_groups_unless_told() {
        let search = Config::default().search;
        assert!(search.everything);
        assert!(!search.follow);
        assert!(!search.by_folder);
        let config: Config = toml::from_str("[search]\nfollow = true\n").unwrap();
        assert!(config.search.follow && config.search.everything);
    }

    #[test]
    fn git_state_shows_but_clean_trees_go_unmarked_unless_told() {
        let git = Config::default().git;
        assert!(git.show);
        assert!(!git.clean);
        let config: Config = toml::from_str("[git]\nclean = true\n").unwrap();
        assert!(config.git.show);
        assert!(config.git.clean);
    }

    #[test]
    fn folder_sizes_count_on_demand_within_part_twos_caps_unless_told() {
        let sizes = Config::default().sizes;
        assert!(!sizes.always_on);
        assert_eq!((sizes.max_depth, sizes.max_entries), (16, 100_000));
        let config: Config = toml::from_str("[sizes]\nalways_on = true\n").unwrap();
        assert!(config.sizes.always_on);
        assert_eq!(config.sizes.max_depth, 16);
    }

    #[test]
    fn pictures_open_in_the_viewer_and_its_strip_and_zoom_read_unless_told() {
        let config = Config::default();
        assert!(config.pictures.open_in_viewer);
        let viewer = &config.viewer;
        assert_eq!((viewer.strip_size, viewer.strip_rows), (96, 1));
        assert!(!viewer.keep_zoom);
        let text = "[pictures]\nopen_in_viewer = false\n[viewer]\nkeep_zoom = true\n";
        let config: Config = toml::from_str(text).unwrap();
        assert!(!config.pictures.open_in_viewer);
        assert!(config.viewer.keep_zoom);
        assert_eq!(config.viewer.strip_size, 96);
    }

    #[test]
    fn the_readers_start_with_one_column_no_contents_and_red_ink_unless_told() {
        let viewer = Config::default().viewer;
        assert!(!viewer.pdf_toc && !viewer.pdf_toc_full && !viewer.pdf_cover);
        assert_eq!((viewer.pdf_toc_width, viewer.pdf_columns), (280, 1));
        assert_eq!(viewer.ink_color, "#e5484d");
        assert_eq!(viewer.ink_width, 2.0);
        assert_eq!(viewer.book_flow, BookFlow::Paginated);
        assert_eq!(viewer.book_columns, 1);
        let text = "[viewer]\npdf_columns = 3\npdf_cover = true\nbook_flow = \"scrolled\"\n";
        let config: Config = toml::from_str(text).unwrap();
        assert_eq!(config.viewer.pdf_columns, 3);
        assert!(config.viewer.pdf_cover);
        assert_eq!(config.viewer.book_flow, BookFlow::Scrolled);
        assert_eq!(config.viewer.strip_size, 96);
    }

    #[test]
    fn the_books_reading_settings_start_at_part_iis_defaults() {
        let books = Config::default().books;
        assert_eq!((books.folder.as_str(), books.server.as_str()), ("", ""));
        assert_eq!((books.font.as_str(), books.mono.as_str()), ("book", "book"));
        assert_eq!((books.size, books.weight, books.min_size), (100, 400, 0));
        assert_eq!((books.paragraph, books.indent), (1.0, 1.5));
        assert_eq!((books.margin, books.gap, books.measure), (48, 6, 72));
        assert_eq!(books.theme, "files");
        assert!(books.hyphenate && books.chapter_title && books.page_progress);
        assert!(!books.invert_pictures);
        // Values set by hand are read as written (the reader keeps each in its range);
        // the keys not given keep their defaults.
        let text = "[books]\nsize = 120\ntheme = \"sepia\"\nline_height = 1.8\n";
        let config: Config = toml::from_str(text).unwrap();
        assert_eq!(config.books.size, 120);
        assert_eq!(config.books.theme, "sepia");
        assert_eq!(config.books.line_height, 1.8);
        assert_eq!(config.books.weight, 400);
    }

    #[test]
    fn new_menu_hides_the_extensions_it_names() {
        let config: Config = toml::from_str("[new_menu]\nhidden = [\".bmp\"]\n").unwrap();
        assert_eq!(config.new_menu.hidden, [".bmp"]);
        assert!(Config::default().new_menu.hidden.is_empty());
    }

    #[test]
    fn undo_keeps_thirty_days_and_a_thousand_operations_unless_told() {
        let undo = Config::default().undo;
        assert_eq!((undo.keep_days, undo.max_ops), (30, 1000));
        let config: Config = toml::from_str("[undo]\nkeep_days = 7\n").unwrap();
        assert_eq!((config.undo.keep_days, config.undo.max_ops), (7, 1000));
    }

    #[test]
    fn deleting_asks_before_the_bin_unless_told() {
        assert!(Config::default().deleting.confirm);
        let config: Config = toml::from_str("[deleting]\nconfirm = false\n").unwrap();
        assert!(!config.deleting.confirm);
    }

    #[test]
    fn pasted_pictures_are_png_named_by_date_unless_told() {
        let pictures = Config::default().pasted_pictures;
        assert_eq!(pictures.format, PictureType::Png);
        assert_eq!(pictures.name, "Pasted %Y-%m-%d %H-%M-%S");
        let config: Config = toml::from_str("[pasted_pictures]\nformat = \"jpg\"\n").unwrap();
        assert_eq!(config.pasted_pictures.format, PictureType::Jpg);
    }

    #[test]
    fn explorer_keeps_win_e_and_folders_until_told() {
        let explorer = Config::default().explorer;
        assert!(!explorer.folders && !explorer.tray_holds_win_e);
        assert_eq!(explorer.win_e_opens, WinEOpens::Explorer);
        assert_eq!(explorer.win_e_folder, "home");
        let text = "[explorer]\nwin_e_opens = \"files\"\nwin_e_folder = 'D:\\work'\n";
        let config: Config = toml::from_str(text).unwrap();
        assert_eq!(config.explorer.win_e_opens, WinEOpens::Files);
        assert_eq!(config.explorer.win_e_folder, r"D:\work");
    }

    #[test]
    fn updates_are_checked_daily_from_the_official_feed_until_told() {
        let updates = Config::default().updates;
        assert_eq!(updates.check, UpdateCheck::Daily);
        assert_eq!(updates.feed, "");
        let text = "[updates]\ncheck = \"off\"\nfeed = \"http://127.0.0.1:8123/latest.json\"\n";
        let config: Config = toml::from_str(text).unwrap();
        assert_eq!(config.updates.check, UpdateCheck::Off);
        assert_eq!(config.updates.feed, "http://127.0.0.1:8123/latest.json");
        assert!(toml::from_str::<Config>("[updates]\ncheck = \"hourly\"\n").is_err());
    }

    #[test]
    fn the_helper_starts_at_sign_in_unless_told_not_to() {
        assert!(Config::default().captures.at_login);
        let config: Config = toml::from_str("[captures]\nat_login = false\n").unwrap();
        assert!(!config.captures.at_login);
    }

    #[test]
    fn captures_take_design_defaults() {
        let captures = Config::default().captures;
        assert!(captures.keys && captures.at_login && captures.copy_recordings);
        assert!(!captures.snip && !captures.follow_window && !captures.audio_two_tracks);
        assert_eq!(captures.ffmpeg, "");
        assert_eq!((captures.gif_fps, captures.gif_offer_mb), (15, 8));
        assert_eq!(captures.max_fps, 60);
        assert_eq!(captures.size, "1280x720");
        assert_eq!(captures.keep_awake, 0);
        assert_eq!(captures.folder, "");
        let text = "[captures]\nkeys = false\nmax_fps = 144\nfolder = 'D:\\Shots'\ngif_fps = 25\n";
        let config: Config = toml::from_str(text).unwrap();
        assert!(!config.captures.keys);
        assert_eq!(config.captures.max_fps, 144);
        assert_eq!(config.captures.folder, r"D:\Shots");
        assert_eq!(config.captures.gif_fps, 25);
        // D-34: the cap is one of five rates.
        assert!(toml::from_str::<Config>("[captures]\nmax_fps = 75\n").is_err());
        for fps in MAX_FPS {
            let text = format!("[captures]\nmax_fps = {fps}\n");
            assert_eq!(
                toml::from_str::<Config>(&text).unwrap().captures.max_fps,
                fps
            );
        }
    }

    #[test]
    fn admin_mode_lasts_one_of_four_spans() {
        assert_eq!(Config::default().admin.minutes, 5);
        let config: Config = toml::from_str("[admin]\nminutes = 15\n").unwrap();
        assert_eq!(config.admin.minutes, 15);
        assert!(toml::from_str::<Config>("[admin]\nminutes = 7\n").is_err());
    }
    #[test]
    fn context_menu_waits_half_a_second_and_pins_nothing_unless_told() {
        let menu = Config::default().context_menu;
        assert_eq!((menu.timeout_ms, menu.pinned.len()), (500, 0));
        let text = "[[context_menu.pinned]]\nverb = \"scan\"\ntitle = \"Scan with Defender\"\n";
        let config: Config = toml::from_str(text).unwrap();
        assert_eq!(config.context_menu.pinned[0].title, "Scan with Defender");
        assert_eq!(config.context_menu.timeout_ms, 500);
    }

    #[test]
    fn link_blank_and_awake_keep_design_defaults_unless_told() {
        // DESIGN 8.2: Link serves nothing, has no relay and lets no one drive until told.
        let config = Config::default();
        assert!(!config.link.serve);
        assert_eq!(config.link.relay, "");
        assert!(!config.link.take_over && !config.link.second && !config.link.mark);
        assert!(!config.blank.while_viewing && !config.blank.ignore_input);
        assert_eq!((config.awake.hours, config.awake.with_server), (0, false));
        let text = "[link]\nserve = true\nrelay = \"wss://relay.example.net\"\ntake_over = true\n\
            [blank]\nwhile_viewing = true\n[awake]\nhours = 8\nwith_server = true\n";
        let config: Config = toml::from_str(text).unwrap();
        assert!(config.link.serve && config.link.take_over && !config.link.mark);
        assert_eq!(config.link.relay, "wss://relay.example.net");
        assert!(config.blank.while_viewing && !config.blank.ignore_input);
        assert_eq!((config.awake.hours, config.awake.with_server), (8, true));
    }

    #[test]
    fn a_relay_is_a_websocket_address_and_keep_awake_lasts_at_most_a_week() {
        for bad in ["https://relay.example.net", "relay.example.net", "wss://"] {
            let text = format!("[link]\nrelay = \"{bad}\"\n");
            assert!(toml::from_str::<Config>(&text).is_err(), "{bad}");
        }
        for good in ["", "wss://relay.example.net", "ws://10.0.0.2:8443"] {
            let text = format!("[link]\nrelay = \"{good}\"\n");
            assert!(toml::from_str::<Config>(&text).is_ok(), "{good}");
        }
        assert!(toml::from_str::<Config>("[awake]\nhours = 168\n").is_ok());
        assert!(toml::from_str::<Config>("[awake]\nhours = 169\n").is_err());
    }
}
