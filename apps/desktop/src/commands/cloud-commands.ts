import type { CloudBadge } from "../bindings";
import { registerCommand } from "./registry";

/** What OneDrive's commands ask of the window (B-28). */
export interface CloudControls {
  /** The OneDrive state of the row under the cursor; null when it isn't a cloud file. */
  state(): CloudBadge | null;
  /** "Always keep on this device" (`keep`) or "Free up space" for what is chosen. */
  set(keep: boolean): void;
}

/**
 * OneDrive's two commands in a cloud file's row menu (B-28). Files only sets what
 * OneDrive watches; OneDrive does the download or frees the space.
 */
export function registerCloudCommands(controls: CloudControls): void {
  registerCommand({
    id: "places.cloud-free",
    on: "tab",
    areas: ["main"],
    title: "Free up space",
    menus: [{ area: "row", group: "cloud", order: 0 }],
    when: () => controls.state() !== null,
    enabled: () => controls.state() !== "onlineOnly",
    why: () =>
      controls.state() === "onlineOnly"
        ? "It's online only already."
        : undefined,
    run: () => controls.set(false),
  });
  registerCommand({
    id: "places.cloud-keep",
    on: "tab",
    areas: ["main"],
    title: "Always keep on this device",
    menus: [{ area: "row", group: "cloud", order: 1 }],
    when: () => controls.state() !== null,
    enabled: () => controls.state() !== "alwaysKept",
    why: () =>
      controls.state() === "alwaysKept"
        ? "It's kept on this device already."
        : undefined,
    run: () => controls.set(true),
  });
}
