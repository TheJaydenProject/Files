import { commands } from "../bindings";
import type { Area } from "./registry";
import { registerCommand } from "./registry";

/** What the window-level commands open or do; main.tsx supplies them. */
export interface AppOpeners {
  palette(): void;
  settings(): void;
  /** Settings, at the Keyboard shortcuts page. */
  shortcuts(): void;
  /** The settings folder, in the source pane. */
  settingsFolder(): void;
  /** The F1 sheet of this window's keys (B-23). */
  keySheet(): void;
  /** Closes the Settings window and puts the keys back on the file list. */
  keysBack(): void;
  /** Opens another window, both panes at home. */
  newWindow(): void;
}

/** These work in the panes and in the Settings window alike. */
const WINDOW_AREAS: Area[] = ["main", "settings"];

/**
 * The window-level commands (keys from DESIGN Part II, "Main window: everything else").
 * They also work while typing, so they reach the palette, the settings window, the key
 * sheet and Exit from any text box.
 */
export function registerAppCommands(open: AppOpeners): void {
  registerCommand({
    id: "palette.open",
    on: "window",
    areas: WINDOW_AREAS,
    title: "Command palette",
    keys: ["Ctrl+Shift+P", "Ctrl+K"],
    inFields: true,
    menus: [{ area: "main", group: "palette", order: 120 }],
    run: () => open.palette(),
  });
  registerCommand({
    id: "window.new",
    on: "window",
    areas: WINDOW_AREAS,
    title: "New window",
    menus: [{ area: "main", group: "palette", order: 121 }],
    run: () => open.newWindow(),
  });
  registerCommand({
    id: "settings.open",
    on: "window",
    areas: WINDOW_AREAS,
    title: "Settings",
    keys: ["Ctrl+,"],
    inFields: true,
    menus: [{ area: "main", group: "settings", order: 10 }],
    run: () => open.settings(),
  });
  // No default key, as in Part II; the palette and the main menu find it.
  registerCommand({
    id: "settings.keys",
    on: "window",
    areas: WINDOW_AREAS,
    title: "Keyboard shortcuts",
    menus: [{ area: "main", group: "settings", order: 11 }],
    run: () => open.shortcuts(),
  });
  registerCommand({
    id: "settings.open-folder",
    on: "window",
    areas: WINDOW_AREAS,
    title: "Open the settings folder",
    menus: [{ area: "main", group: "settings", order: 12 }],
    run: () => open.settingsFolder(),
  });
  registerCommand({
    id: "help.key-sheet",
    on: "window",
    areas: WINDOW_AREAS,
    title: "Keys in this window",
    keys: ["F1"],
    inFields: true,
    menus: [{ area: "main", group: "settings", order: 13 }],
    run: () => open.keySheet(),
  });
  // Esc in the Settings window is a command like any other, so it can be given another key.
  registerCommand({
    id: "frame.keys.back",
    on: "window",
    areas: ["settings"],
    title: "Keys back to the list",
    keys: ["Esc"],
    inFields: true,
    palette: false,
    run: () => open.keysBack(),
  });
  registerCommand({
    id: "app.exit",
    on: "window",
    areas: WINDOW_AREAS,
    title: "Exit Files",
    keys: ["Ctrl+Shift+Q"],
    inFields: true,
    menus: [{ area: "main", group: "exit", order: 20 }],
    run: async () => {
      const result = await commands.appExit();
      if (result.status === "error") {
        console.error(`Exit failed: ${result.error.message}`);
      }
    },
  });
}
