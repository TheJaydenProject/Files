import type {
  Config_Serialize,
  Material,
  SettingValue,
  Theme,
} from "../../bindings";

/** A save that failed, shown under the row it came from. */
export interface SaveError {
  key: string;
  message: string;
}

/** What every section of the Settings window gets. */
export interface SectionProps {
  config: Config_Serialize;
  /** Whether a row with these words shows under the "Find a setting" filter. */
  isShown(words: readonly string[]): boolean;
  save(key: string, value: SettingValue): void;
  saveError: SaveError | null;
}

export const THEMES: readonly { value: Theme; label: string }[] = [
  { value: "dark", label: "Dark" },
  { value: "light", label: "Light" },
  { value: "system", label: "Follow Windows" },
];

export const MATERIALS: readonly { value: Material; label: string }[] = [
  { value: "mica", label: "Mica" },
  { value: "mica-alt", label: "Mica Alt" },
  { value: "acrylic", label: "Acrylic" },
  { value: "blur", label: "Blur" },
  { value: "none", label: "None" },
];

/** `copying.links`'s choices, as Part II's catalog words them. */
export const LINK_CHOICES: readonly { value: string; label: string }[] = [
  { value: "ask", label: "Ask" },
  { value: "copy", label: "Copy targets" },
  { value: "make", label: "Make links" },
  { value: "skip", label: "Skip" },
];

/** The number settings' ranges (Part II's catalog; Rust clamps them where used too). */
export const NUMBER_RANGES: Readonly<
  Record<string, { min: number; max: number }>
> = {
  "cache.trust_listing_seconds": { min: 0, max: 86_400 },
  "cache.max_age_days": { min: 0, max: 3650 },
  "cache.max_size_gib": { min: 0, max: 100_000 },
  "cache.min_free_gib": { min: 0, max: 100_000 },
  "cache.look_seconds": { min: 5, max: 86_400 },
  // At most a week; 0: until turned off.
  "awake.hours": { min: 0, max: 168 },
  // A walk's caps (B-34): deeper than 64 levels or past 50 million entries isn't a
  // folder anyone sizes, and a walk needs at least one level and some entries.
  "sizes.max_depth": { min: 1, max: 64 },
  // Each entry a walk keeps takes memory: 5 million is about 1 GB (13A fix X19).
  "sizes.max_entries": { min: 1000, max: 5_000_000 },
};

export type TypedNumber =
  { kind: "ok"; value: number } | { kind: "refused"; message: string };

const count = (n: number) => n.toLocaleString("en-US");

/** "From 1,000 to 5,000,000.": a ranged setting's help says its range (13A fix X27). */
export function rangeWords(key: string): string {
  const range = NUMBER_RANGES[key];
  return range === undefined
    ? ""
    : `From ${count(range.min)} to ${count(range.max)}.`;
}

/**
 * What a number box holds for `key`: a whole number inside the range, or refused when
 * it is empty or not a number, saying the range (13A fix X27): an empty box was saved
 * as the least the setting takes.
 */
export function readTyped(key: string, typed: string): TypedNumber {
  const number = Number(typed);
  if (typed.trim() === "" || !Number.isFinite(number)) {
    const range = NUMBER_RANGES[key];
    return {
      kind: "refused",
      message:
        range === undefined
          ? "Type a number."
          : `Type a number from ${count(range.min)} to ${count(range.max)}.`,
    };
  }
  return { kind: "ok", value: clampNumber(key, number) };
}

/** A typed number for `key`, whole and inside its range; anything unreadable is its
 * lowest value. */
export function clampNumber(key: string, typed: number): number {
  const range = NUMBER_RANGES[key] ?? { min: 0, max: Number.MAX_SAFE_INTEGER };
  if (!Number.isFinite(typed)) return range.min;
  return Math.min(range.max, Math.max(range.min, Math.trunc(typed)));
}

/** `look.scale`'s steps, as Ctrl+Shift+= and Ctrl+Shift+- take them: 0.5 to 3.0. */
export const SCALES: readonly number[] = Array.from(
  { length: 26 },
  (_, i) => (5 + i) / 10,
);

/**
 * Words that find each row: its label, its key in config.toml, its section and its
 * choices. Only settings whose feature is built have a row; the rest stay hidden.
 */
export const ROW_WORDS = {
  theme: ["Theme", "look.theme", "Look", ...THEMES.map((t) => t.label)],
  material: [
    "Window material",
    "look.material",
    "Look",
    "backdrop",
    "transparency",
    ...MATERIALS.map((m) => m.label),
  ],
  scale: ["Interface scale", "look.scale", "Look", "zoom", "size"],
  hidden: ["Show hidden files", "folders.hidden", "Folders", "dot"],
  system: ["Show system files", "folders.system", "Folders", "desktop.ini"],
  previewHandlers: [
    "Preview other kinds with Windows' preview handlers",
    "folders.preview_handlers",
    "Folders",
    "Office docx font",
  ],
  sizesDepth: [
    "Folder sizes read this many levels deep",
    "sizes.max_depth",
    "Folders",
    "depth",
  ],
  sizesEntries: [
    "Folder sizes stop after this many entries",
    "sizes.max_entries",
    "Folders",
    "limit",
  ],
  favourites: ["Favourites bar", "window.favourites", "Window", "favorites"],
  treeFollow: [
    "The folder tree follows the active pane",
    "tree.follow",
    "Window",
  ],
  treeWsl: ["WSL distros in the folder tree", "tree.wsl", "Window", "Linux"],
  keys: ["Keyboard shortcuts", "keys", "shortcut", "keyboard", "hotkey"],
  file: ["Settings file", "config.toml", "Open the settings folder"],
  explorerFolders: [
    "Open folders in Files",
    "explorer.folders",
    "Windows",
    "File Explorer",
  ],
  winE: [
    "Win+E opens",
    "explorer.win_e_opens",
    "win_e_folder",
    "Windows",
    "File Explorer",
  ],
  trayWinE: [
    "Hold Win+E in the tray",
    "explorer.tray_holds_win_e",
    "Windows",
    "hotkey",
  ],
  links: [
    "Register Files links",
    "files-app",
    "files.viewer",
    "files.text",
    "files.book",
    "files.link",
    "Windows",
    "URL",
    "deep link",
  ],
  viewerSwitch: [
    "Open pictures, PDFs and books in Files' viewer",
    "pictures.open_in_viewer",
    "pictures",
    "PDF",
    "books",
    "reader",
    "viewer",
  ],
  pictureApp: [
    "Offer Files for pictures",
    "Windows",
    "Default apps",
    "pictures",
    "photos",
    "viewer",
  ],
  pdfApp: [
    "Offer Files for PDFs",
    "Windows",
    "Open with",
    "Default apps",
    "PDF",
    "reader",
  ],
  restartExplorer: ["Restart File Explorer", "Windows"],
  captureKeys: [
    "Capture keys",
    "captures.keys",
    "Captures",
    "PrtSc",
    "Print Screen",
    "screenshot",
    "hotkey",
  ],
  captureAtLogin: [
    "Start capture mode at login",
    "captures.at_login",
    "Captures",
    "tray",
    "sign in",
  ],
  captureSnip: [
    "Win+Shift+S snips a region",
    "captures.snip",
    "Captures",
    "Snipping Tool",
    "Restart File Explorer",
  ],
  captureFollow: [
    "Follow the clicked window",
    "captures.follow_window",
    "Captures",
    "recording",
  ],
  captureCopy: [
    "Copy finished recordings to the clipboard",
    "captures.copy_recordings",
    "Captures",
    "recording",
  ],
  captureHdr: [
    "Tone-map HDR screens",
    "captures.hdr_tonemap",
    "Captures",
    "HDR",
    "washed out",
  ],
  captureTracks: [
    "Record sound as two tracks",
    "captures.audio_two_tracks",
    "Captures",
    "microphone",
    "audio",
  ],
  captureAwake: [
    "Keep awake for",
    "captures.keep_awake",
    "Captures",
    "sleep",
    "screen saver",
  ],
  captureFps: [
    "Record at most",
    "captures.max_fps",
    "Captures",
    "frame rate",
    "fps",
  ],
  captureGifFps: [
    "Make the GIF",
    "captures.gif_fps",
    "Captures",
    "GIF",
    "frame rate",
  ],
  captureGifOffer: [
    "Offer an MP4 for GIFs over (MB)",
    "captures.gif_offer_mb",
    "Captures",
    "GIF",
    "MP4",
  ],
  captureFolder: [
    "Captures folder…",
    "captures.folder",
    "Captures",
    "Pictures",
    "where captures go",
  ],
  capturePng: [
    "Transparent pictures are always PNG.",
    "Captures",
    "PNG",
    "transparent",
  ],
  gitShow: ["Show git state", "git.show", "Git", "badges", "branch"],
  gitClean: [
    "Also mark clean files and folders",
    "git.clean",
    "Git",
    "tick",
    "tracked",
  ],
  searchEverything: [
    "Search the whole PC with Everything",
    "search.everything",
    "Search",
    "voidtools",
    "index",
  ],
  searchFollow: [
    "The other pane follows the result under the cursor",
    "search.follow",
    "Search",
    "Show in other pane",
  ],
  searchByFolder: ["Group the results by folder", "search.by_folder", "Search"],
  copyingLinks: [
    "Links when copying between places",
    "copying.links",
    "Copying",
    "symbolic links",
    "junctions",
    ...LINK_CHOICES.map((c) => c.label),
  ],
  netCache: [
    "Keep the last listing of each remote folder",
    "net.cache",
    "Remote files",
    "cache",
    "offline",
  ],
  netFind: [
    "List big SSH folders with find on the server",
    "net.find",
    "Remote files",
    "SFTP",
    "speed",
  ],
  netPageant: [
    "Sign in to SSH servers with keys from Pageant",
    "net.pageant",
    "Remote files",
    "Pageant",
    "PuTTY",
    "agent",
  ],
  cacheTrust: [
    "Trust a listing for",
    "cache.trust_listing_seconds",
    "Remote files",
    "check the server",
  ],
  cacheMaxAge: [
    "Keep unused remote files for",
    "cache.max_age_days",
    "Remote files",
    "days",
  ],
  cacheMaxSize: [
    "Cache size for each server",
    "cache.max_size_gib",
    "Remote files",
    "GiB",
  ],
  cacheMinFree: [
    "Free space to leave on the drive",
    "cache.min_free_gib",
    "Remote files",
    "GiB",
  ],
  cacheLook: [
    "Clean up the cache every",
    "cache.look_seconds",
    "Remote files",
    "cleanup interval",
  ],
  cacheJobsKeep: [
    "Cache files that jobs download",
    "cache.jobs_keep",
    "Remote files",
    "copies, archives and searches",
  ],
  terminalShell: [
    "Shell",
    "terminal.shell",
    "Terminal",
    "Automatic (first found)",
    "pwsh",
    "powershell",
    "cmd",
  ],
  terminalProgram: [
    "Shell program",
    "terminal.program",
    "Terminal",
    "From PATH",
  ],
  terminalSize: ["Text size", "terminal.size", "Terminal", "font"],
  terminalClose: [
    "Close the terminal when the shell exits",
    "terminal.close",
    "Terminal",
  ],
  terminalHistory: ["Shell history", "terminal.history", "Terminal"],
  terminalMarks: [
    "Follow other shells' folder marks",
    "terminal.marks",
    "Terminal",
    "OSC 7",
    "Git Bash",
  ],
  linkKey: [
    "This PC's Link key",
    "link.key",
    "Link",
    "fingerprint",
    "id",
    "remote",
  ],
  linkServe: [
    "Server mode",
    "link.serve",
    "Link",
    "remote",
    "firewall",
    "see and drive",
  ],
  linkRelay: ["Relay", "link.relay", "Link", "wss", "internet"],
  linkTakeOver: [
    "Let viewers drive this PC",
    "link.take_over",
    "Link",
    "take over",
    "keyboard",
    "mouse",
  ],
  linkSecond: [
    "Show the viewer's pointer as a second cursor",
    "link.second",
    "Link",
    "pointer",
  ],
  linkMark: [
    "Let the viewer draw marks on this screen",
    "link.mark",
    "Link",
    "mark",
  ],
  linkPeers: [
    "Allowed without asking",
    "link.peer",
    "Link",
    "Forget",
    "paired",
  ],
  blankWhileViewing: [
    "Blank while someone is viewing",
    "blank.while_viewing",
    "Link",
    "screen",
    "black",
  ],
  blankIgnoreInput: [
    "Also ignore this PC's keyboard and mouse",
    "blank.ignore_input",
    "Link",
    "input",
  ],
  awakeHours: ["Keep awake lasts", "awake.hours", "Link", "tray", "sleep"],
  awakeWithServer: [
    "Keep this PC awake while server mode is on",
    "awake.with_server",
    "Link",
    "sleep",
  ],
} satisfies Record<string, readonly string[]>;

/** `terminal.shell`'s choices (DESIGN Settings catalog). */
export const SHELLS: readonly {
  value: "auto" | "pwsh" | "powershell" | "cmd";
  label: string;
}[] = [
  { value: "auto", label: "Automatic (first found)" },
  { value: "pwsh", label: "pwsh" },
  { value: "powershell", label: "powershell" },
  { value: "cmd", label: "cmd" },
];

/** What "Register Files links" says its links open. */
export const LINKS_HELP =
  "Lets web pages and other apps open Files with files-app:// links, such as files-app://settings, pictures with files.viewer: links, text files with files.text: links, books with files.book: links and Link PCs with files.link: links. Links that would change something ask you first.";

/** The rows of each section, in the order Part II stacks the sections. */
export const SECTION_ROWS = {
  look: [ROW_WORDS.theme, ROW_WORDS.material, ROW_WORDS.scale],
  folders: [
    ROW_WORDS.hidden,
    ROW_WORDS.system,
    ROW_WORDS.previewHandlers,
    ROW_WORDS.sizesDepth,
    ROW_WORDS.sizesEntries,
  ],
  window: [ROW_WORDS.favourites, ROW_WORDS.treeFollow, ROW_WORDS.treeWsl],
  captures: [
    ROW_WORDS.captureKeys,
    ROW_WORDS.captureAtLogin,
    ROW_WORDS.captureSnip,
    ROW_WORDS.captureFollow,
    ROW_WORDS.captureCopy,
    ROW_WORDS.captureHdr,
    ROW_WORDS.captureTracks,
    ROW_WORDS.captureAwake,
    ROW_WORDS.captureFps,
    ROW_WORDS.captureGifFps,
    ROW_WORDS.captureGifOffer,
    ROW_WORDS.captureFolder,
    ROW_WORDS.capturePng,
  ],
  windows: [
    ROW_WORDS.explorerFolders,
    ROW_WORDS.winE,
    ROW_WORDS.trayWinE,
    ROW_WORDS.links,
    ROW_WORDS.viewerSwitch,
    ROW_WORDS.pictureApp,
    ROW_WORDS.pdfApp,
    ROW_WORDS.restartExplorer,
  ],
  git: [ROW_WORDS.gitShow, ROW_WORDS.gitClean],
  link: [
    ROW_WORDS.linkServe,
    ROW_WORDS.linkRelay,
    ROW_WORDS.linkTakeOver,
    ROW_WORDS.linkSecond,
    ROW_WORDS.linkMark,
    ROW_WORDS.linkKey,
    ROW_WORDS.linkPeers,
    ROW_WORDS.blankWhileViewing,
    ROW_WORDS.blankIgnoreInput,
    ROW_WORDS.awakeHours,
    ROW_WORDS.awakeWithServer,
  ],
  search: [
    ROW_WORDS.searchEverything,
    ROW_WORDS.searchFollow,
    ROW_WORDS.searchByFolder,
  ],
  copying: [ROW_WORDS.copyingLinks],
  remote: [
    ROW_WORDS.netCache,
    ROW_WORDS.netFind,
    ROW_WORDS.netPageant,
    ROW_WORDS.cacheTrust,
    ROW_WORDS.cacheMaxAge,
    ROW_WORDS.cacheMaxSize,
    ROW_WORDS.cacheMinFree,
    ROW_WORDS.cacheLook,
    ROW_WORDS.cacheJobsKeep,
  ],
  terminal: [
    ROW_WORDS.terminalShell,
    ROW_WORDS.terminalProgram,
    ROW_WORDS.terminalSize,
    ROW_WORDS.terminalClose,
    ROW_WORDS.terminalHistory,
    ROW_WORDS.terminalMarks,
  ],
} satisfies Record<string, readonly (readonly string[])[]>;
