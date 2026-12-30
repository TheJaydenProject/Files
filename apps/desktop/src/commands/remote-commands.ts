import { registerCommand } from "./registry";

/** What the remote-place commands ask of the window. */
export interface RemoteControls {
  /** Connect… (net.dialog). */
  connect(): void;
  /** Connections…: the live connections and the saved ones. */
  connections(): void;
}

/**
 * Remote places (DESIGN FR-10, Part II "Remote folders"): Connect… (Ctrl+Shift+S) and
 * Connections… sit after Paste in the main menu, as Part II lists them.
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
}
