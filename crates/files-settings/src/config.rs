use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

/// `config.toml`: your preferences (DESIGN 8.2). Every field has a default, so a
/// missing key or section never fails; later slices add their sections here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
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
    pub pasted_pictures: PastedPicturesConfig,
    pub context_menu: ContextMenuConfig,
    pub admin: AdminConfig,
    pub captures: CapturesConfig,
    pub explorer: ExplorerConfig,
    pub updates: UpdatesConfig,
    pub thumbs: ThumbsConfig,
    pub pictures: PicturesConfig,
    pub viewer: ViewerConfig,
    pub sizes: SizesConfig,
    pub git: GitConfig,
    pub search: SearchConfig,
    /// `[[favourite]]` entries, in the order shown.
    #[serde(rename = "favourite")]
    pub favourites: Vec<Favourite>,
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
            pasted_pictures: PastedPicturesConfig::default(),
            context_menu: ContextMenuConfig::default(),
            admin: AdminConfig::default(),
            captures: CapturesConfig::default(),
            explorer: ExplorerConfig::default(),
            updates: UpdatesConfig::default(),
            thumbs: ThumbsConfig::default(),
            pictures: PicturesConfig::default(),
            viewer: ViewerConfig::default(),
            sizes: SizesConfig::default(),
            git: GitConfig::default(),
            search: SearchConfig::default(),
            favourites: Vec::new(),
            keys: IndexMap::new(),
        }
    }
}

/// The frame rates a recording may be capped at (DESIGN D-34).
pub const MAX_FPS: [u32; 5] = [30, 60, 120, 144, 240];

/// `[captures]`: the resident helper and screen captures (DESIGN 8.2, FR-16, D-34).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct ExplorerConfig {
    /// Folders open in Files.
    pub folders: bool,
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum WinEOpens {
    Explorer,
    Files,
}

/// `[updates]`: automatic updates (DESIGN 8.2, B-2, D-32). The update public key is built
/// into the app, never set here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct UpdatesConfig {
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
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

/// `[viewer]`: the image viewer (DESIGN 8.2, FR-11). The PDF and book keys come with
/// their slices.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct ViewerConfig {
    /// The thumbnail strip's pictures, in pixels.
    pub strip_size: u32,
    pub strip_rows: u32,
    /// A new picture keeps the zoom and position (`K`), until toggled.
    pub keep_zoom: bool,
}

impl Default for ViewerConfig {
    fn default() -> Self {
        Self {
            strip_size: 96,
            strip_rows: 1,
            keep_zoom: false,
        }
    }
}

/// `[sizes]`: folder sizes (DESIGN 8.2, FR-8, B-34).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct SizesConfig {
    /// `sizes.always-on`: folders on this PC's own disks show their sizes as they list.
    pub always_on: bool,
    /// A walk reads folders this many levels deep at most.
    pub max_depth: u32,
    /// A walk stops after this many entries.
    #[specta(type = u32)]
    pub max_entries: u64,
}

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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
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

/// How often Files looks for a new version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum UpdateCheck {
    Daily,
    Weekly,
    Off,
}

/// `[context_menu]`: Windows menu entries pinned into Files' row menu (DESIGN 8.2, B-9).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct ContextMenuConfig {
    /// A pinned entry slower than this is reported, not silently dropped.
    pub timeout_ms: u32,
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub struct PinnedEntry {
    pub verb: String,
    pub title: String,
}

/// `[pasted_pictures]`: a picture pasted into a folder becomes a file (DESIGN 8.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct PastedPicturesConfig {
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum PictureType {
    #[default]
    Png,
    Jpg,
}

/// `[deleting]`: whether Del asks first (DESIGN 8.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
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

/// How long admin mode may last, in minutes.
pub const ADMIN_MINUTES: [u32; 4] = [1, 5, 15, 30];

/// `[admin]`: how long admin mode lasts once on (DESIGN 8.2, §7.4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct AdminConfig {
    /// 1, 5, 15 or 30.
    #[serde(deserialize_with = "one_of_the_admin_minutes")]
    #[specta(type = u32)]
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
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
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct NewMenuConfig {
    /// The ShellNew extensions not shown, e.g. `[".bmp"]`.
    pub hidden: Vec<String>,
}

/// A favourite place: shown in the tree and the favourites bar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub struct Favourite {
    pub name: String,
    /// An address the panes accept; it may be gone by now.
    pub place: String,
}

/// `[window]` in config.toml (DESIGN 8.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct WindowConfig {
    /// The favourites bar.
    pub favourites: bool,
    /// The File buttons: Copy, Move, Rename, New Folder, Delete, Properties.
    pub buttons: bool,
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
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
    pub dates: DateStyle,
    /// A double click on empty space goes up a folder.
    pub up_on_double_click: bool,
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
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum DateStyle {
    /// Today, Yesterday, a weekday, then the date.
    #[default]
    Relative,
    Date,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct TreeConfig {
    /// The folder tree opens to the active pane's folder as it changes.
    pub follow: bool,
}

impl Default for TreeConfig {
    fn default() -> Self {
        Self { follow: true }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct LookConfig {
    pub theme: Theme,
    pub scale: f64,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Dark,
    Light,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, specta::Type)]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(untagged)]
pub enum KeyBinding {
    Add(String),
    Replace(Vec<String>),
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
