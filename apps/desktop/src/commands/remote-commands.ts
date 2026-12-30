import { registerCommand } from "./registry";

/** What the remote-place commands ask of the window. */
export interface RemoteControls {
  /** Connect… (net.dialog). */
  connect(): void;
  /** Connections…: the live connections and the saved ones. */
  connections(): void;
  /** Cache… (net.cache): the cached copies and the last cleanup. */
  cache(): void;
  /** Forgets the cached copy of the file under the cursor. */
  clearFile(): void;
  /** Forgets the active pane's folder: its listing and the copies in it. */
  clearFolder(): void;
  /** Forgets the whole cache. */
  clearAll(): void;
  /** Reads the active pane's folder from the server again (with `deep`, forgetting
   * what is cached under it too). */
  refreshFromServer(deep: boolean): void;
  /** Cleans the cache up now, by `[cache]`. */
  cleanUp(): void;
}

/**
 * Remote places (DESIGN FR-10, Part II "Remote folders"): Connect… (Ctrl+Shift+S),
 * Connections… and Cache… sit after Paste in the main menu, as Part II lists them; the
 * Cache dialog's commands are in the palette, with no keys of their own.
 */
export function registerRemoteCommands(controls: RemoteControls): void {
  registerCommand({
    id: "net.connect",
    on: "window",
    areas: ["main"],
    title: "Connect…",
    keys: ["Ctrl+Shift+S"],
    menus: [{ area: "main", group: "remote", order: 135 }],
    run: () => controls.connect(),
  });
  registerCommand({
    id: "net.connections",
    on: "window",
    areas: ["main"],
    title: "Connections…",
    menus: [{ area: "main", group: "remote", order: 136 }],
    run: () => controls.connections(),
  });
  registerCommand({
    id: "net.cache",
    on: "window",
    areas: ["main"],
    title: "Cache…",
    menus: [{ area: "main", group: "remote", order: 137 }],
    run: () => controls.cache(),
  });
  // Each reaches its control only when run: a test's controls may leave some out.
  const palette: [string, string, () => void][] = [
    [
      "net.cache-clear-file",
      "Clear file from cache",
      () => controls.clearFile(),
    ],
    [
      "net.cache-clear-folder",
      "Clear folder from cache",
      () => controls.clearFolder(),
    ],
    ["net.cache-clear", "Clear cache", () => controls.clearAll()],
    [
      "net.refresh-from-server",
      "Refresh from server",
      () => controls.refreshFromServer(false),
    ],
    [
      "net.refresh-from-server-deep",
      "Refresh from server with subfolders",
      () => controls.refreshFromServer(true),
    ],
    ["net.cache-cleanup", "Clean up cache", () => controls.cleanUp()],
  ];
  for (const [id, title, run] of palette) {
    registerCommand({
      id,
      on: "tab",
      areas: ["main"],
      title,
      run: () => run(),
    });
  }
}
