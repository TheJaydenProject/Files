import { commands } from "../bindings";
import { registerCommand } from "./registry";

/**
 * The window-level commands of Slice 0 (keys from DESIGN Part II, "Main window:
 * everything else"). They also work while typing, so they reach the palette, the
 * settings window and Exit from any text box.
 */
export function registerAppCommands(open: {
  palette(): void;
  settings(): void;
}): void {
  registerCommand({
    id: "palette.open",
    on: "window",
    areas: ["main"],
    title: "Command palette",
    keys: ["Ctrl+Shift+P", "Ctrl+K"],
    inFields: true,
    menus: [{ area: "main", group: "app", order: 10 }],
    run: () => open.palette(),
  });
  registerCommand({
    id: "settings.open",
    on: "window",
    areas: ["main"],
    title: "Settings",
    keys: ["Ctrl+,"],
    inFields: true,
    menus: [{ area: "main", group: "app", order: 20 }],
    run: () => open.settings(),
  });
  registerCommand({
    id: "app.exit",
    on: "window",
    areas: ["main"],
    title: "Exit Files",
    keys: ["Ctrl+Shift+Q"],
    inFields: true,
    menus: [{ area: "main", group: "app", order: 30 }],
    run: async () => {
      const result = await commands.appExit();
      if (result.status === "error") {
        console.error(`Exit failed: ${result.error.message}`);
      }
    },
  });
}
