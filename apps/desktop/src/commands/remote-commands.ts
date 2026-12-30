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
  /** Whether `place` (the active pane's folder when undefined) is a share's path. */
  canMap(place: string | undefined): boolean;
  /** Whether `place`'s drive is one Files mapped. */
  canDisconnect(place: string | undefined): boolean;
  /** Map to a drive letter… (smb.map) for `place`, or the active pane's folder. */
  mapDrive(place: string | undefined): void;
  /** Disconnect drive for `place`'s drive, or the active pane's. */
  disconnectDrive(place: string | undefined): void;
  /** Sign in to the active pane's share or server (smb.signin). */
  signIn(): void;
  /** Whether the active pane's cursor is on a file on a server. */
  canEdit(): boolean;
  /** Edit (Shift+F4): the cursor's remote file through a copy on this PC. */
  edit(): void;
  /** Whether the active pane shows a place on a server. */
  isRemotePane(): boolean;
  /** Reconnect: the active pane's server, disconnected and connected again. */
  reconnect(): void;
  /** Whether the cursor's remote file can go to the other pane (a folder on this PC). */
  canCopyToOther(): boolean;
  /** Copy to other pane: the cursor's remote file downloaded there. */
  copyToOther(): void;
}

/** The place a menu was opened on (a breadcrumb's), if it names one. */
function placeOf(args: unknown): string | undefined {
  if (typeof args !== "object" || args === null || !("place" in args))
    return undefined;
  const place = (args as { place: unknown }).place;
  return typeof place === "string" ? place : undefined;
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
  // Part II: Shift+F4 "Edit"; the row menu also has "Edit and upload".
  registerCommand({
    id: "net.edit",
    on: "tab",
    areas: ["main"],
    title: "Edit",
    keys: ["Shift+F4"],
    menus: [{ area: "pane", group: "remote", order: 10 }],
    when: () => controls.canEdit(),
    run: () => controls.edit(),
  });
  registerCommand({
    id: "net.edit-and-upload",
    on: "tab",
    areas: ["main"],
    title: "Edit and upload",
    menus: [
      { area: "row", group: "edit", order: 10 },
      { area: "pane", group: "remote", order: 11 },
    ],
    when: () => controls.canEdit(),
    run: () => controls.edit(),
  });
  // Part II's pane menu for a remote place: Copy to other pane, Reconnect.
  registerCommand({
    id: "net.copy-to-other-pane",
    on: "tab",
    areas: ["main"],
    title: "Copy to other pane",
    menus: [{ area: "pane", group: "remote", order: 12 }],
    when: () => controls.canCopyToOther(),
    run: () => controls.copyToOther(),
  });
  registerCommand({
    id: "net.reconnect",
    on: "tab",
    areas: ["main"],
    title: "Reconnect",
    menus: [{ area: "pane", group: "remote", order: 13 }],
    when: () => controls.isRemotePane(),
    run: () => controls.reconnect(),
  });
  // Part II's row, tab, breadcrumb and tree menus end with these two.
  const driveMenus = (order: number) =>
    (["row", "tab", "crumb", "tree"] as const).map((area) => ({
      area,
      group: "drive",
      order,
    }));
  registerCommand({
    id: "smb.map",
    on: "tab",
    areas: ["main"],
    title: "Map to a drive letter…",
    menus: driveMenus(190),
    when: () => controls.canMap(undefined),
    run: (_ctx, args) => controls.mapDrive(placeOf(args)),
  });
  registerCommand({
    id: "smb.disconnect",
    on: "tab",
    areas: ["main"],
    title: "Disconnect drive",
    menus: driveMenus(191),
    when: () => controls.canDisconnect(undefined),
    run: (_ctx, args) => controls.disconnectDrive(placeOf(args)),
  });
  registerCommand({
    id: "smb.sign-in",
    on: "tab",
    areas: ["main"],
    title: "Sign in to this share…",
    when: () => controls.canMap(undefined),
    run: () => controls.signIn(),
  });
}
