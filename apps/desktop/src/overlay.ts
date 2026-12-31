// Which overlay covers the main window. It lives outside React so the commands,
// registered once at startup, can open it.

export type Overlay =
  | "palette"
  | "settings"
  /** Settings, opened at the Keyboard shortcuts page. */
  | "shortcuts"
  /** Settings, opened at Link (the tray's "Link settings…"). */
  | "linkSettings"
  /** The F1 sheet of the window's keys. */
  | "keys"
  | "goto"
  | "recent"
  /** New…: a new file's name, with its extension. */
  | "newFile"
  /** A yes-or-no question before an operation, Del's (ops.confirm). */
  | "confirm"
  /** Files' Properties for what is selected (shell.props). */
  | "properties"
  /** Copy to folder… or Move to folder… (ops.target). */
  | "target"
  /** What is holding this? (held.what). */
  | "held"
  /** The notifications, newest first (Ctrl+Shift+J). */
  | "notes"
  /** Finished jobs… (ops.finished). */
  | "finished"
  /** Partial files copies left when Files last stopped first. */
  | "partials"
  /** Versions, window-open times and crash reports (DESIGN 13). */
  | "diagnostics"
  /** Find duplicates… (B-16): the search under the pane's folder, and what it found. */
  | "duplicates"
  /** Search names (Ctrl+F): what to look for, and where. */
  | "search"
  /** Rename by rules (Ctrl+M): the rules and their preview (rename.dialog). */
  | "rename"
  /** Compare and sync the two panes (B-15): the comparison and the sync's preview. */
  | "compare"
  /** Extract to… (archive.extractTo): the folder the chosen items go in. */
  | "extractTo"
  /** Compress to zip or 7z… (archive.compress): the archive's name, kind and folder. */
  | "compress"
  /** Trim the recording… (captures.trim): the key frames, the start and the end. */
  | "captureTrim"
  /** Make a GIF of the recording… (captures.gif): its size and frame rate. */
  | "captureGif"
  /** Rename and file away… (captures.fileAway): the name, and the folder. */
  | "captureFileAway"
  /** Captures folder… (captures.folder): where captures go. */
  | "captureFolder"
  /** A recording is running. Stop it and exit? (exit.ask) */
  | "exitAsk"
  /** Connect… (net.dialog): a remote place, saved or typed. */
  | "connect"
  /** Connections…: the live connections and the saved ones. */
  | "connections"
  /** Save, Open or Delete workspace… (B-38): a name, or one of the workspaces kept. */
  | "workspace"
  /** Cache… (net.cache): the cached copies of remote files and the last cleanup. */
  | "cache"
  /** smb.map, smb.signin or smb.ask, as an SMB command asked. */
  | "smb"
  /** A changed host key Files blocked: both keys and Forget the old key. */
  | "keyChanged"
  /** Books folder… (books.folder): where the Books shelf reads its books. */
  | "booksFolder"
  | null;

/** Whether the overlay is the Settings window, whose keys are the "settings" area's. */
export function isSettingsOverlay(overlay: Overlay): boolean {
  return (
    overlay === "settings" ||
    overlay === "shortcuts" ||
    overlay === "linkSettings"
  );
}

let current: Overlay = null;
const listeners = new Set<() => void>();

export function getOverlay(): Overlay {
  return current;
}

/** Opening one overlay closes the other. */
export function setOverlay(next: Overlay): void {
  if (next === current) return;
  current = next;
  for (const listener of listeners) listener();
}

/** The dialog `which` closes, while it is still the open overlay: one that closes late,
 * after another took the window (exit.ask's reply after the quit question opened, review
 * H4), leaves that one alone. */
export function closeOverlay(which: Overlay): void {
  if (current === which) setOverlay(null);
}

export function subscribeOverlay(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}
