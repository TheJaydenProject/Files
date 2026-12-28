import { beforeEach, expect, test } from "bun:test";
import { type AppOpeners, registerAppCommands } from "./app-commands";
import { buildKeymap } from "./keymap";
import { menuEntries } from "./menus";
import { getCommand, listCommands, resetRegistryForTests } from "./registry";

beforeEach(() => resetRegistryForTests());

/** Openers that write down which one ran. */
function openers(opened: string[] = []): AppOpeners {
  return {
    palette: () => opened.push("palette"),
    settings: () => opened.push("settings"),
    shortcuts: () => opened.push("shortcuts"),
    settingsFolder: () => opened.push("folder"),
    keySheet: () => opened.push("sheet"),
    keysBack: () => opened.push("back"),
    newWindow: () => opened.push("newWindow"),
    diagnostics: () => opened.push("diagnostics"),
    logFolder: () => opened.push("logs"),
  };
}

test("registers the window commands with their default keys", () => {
  registerAppCommands(openers());
  const km = buildKeymap(listCommands(), {});
  expect(km.lookup("main", "Ctrl+Shift+P")).toBe("palette.open");
  expect(km.lookup("main", "Ctrl+K")).toBe("palette.open");
  expect(km.lookup("main", "Ctrl+,")).toBe("settings.open");
  expect(km.lookup("main", "Ctrl+Shift+Q")).toBe("app.exit");
  expect(km.lookup("main", "F1")).toBe("help.key-sheet");
  expect(km.keysFor("settings.keys")).toEqual([]);
  expect(km.keysFor("settings.open-folder")).toEqual([]);
});

test("in the Settings window Esc gives the keys back to the list, and the window keys still work", () => {
  registerAppCommands(openers());
  const km = buildKeymap(listCommands(), {});
  expect([km.invalid, km.conflicts]).toEqual([[], []]);
  expect(km.lookup("settings", "Esc")).toBe("frame.keys.back");
  // In the panes Esc stays with the quick filter and the address bar.
  expect(km.lookup("main", "Esc")).toBeUndefined();
  for (const keys of ["F1", "Ctrl+Shift+P", "Ctrl+,", "Ctrl+Shift+Q"]) {
    expect(km.lookup("settings", keys)).toBe(km.lookup("main", keys));
  }
  // The Settings window is a text box's world: these must fire from one.
  expect(km.inFields("frame.keys.back")).toBe(true);
  expect(km.inFields("help.key-sheet")).toBe(true);
});

test("the open commands call their openers", async () => {
  const opened: string[] = [];
  registerAppCommands(openers(opened));
  for (const id of [
    "settings.open",
    "palette.open",
    "settings.keys",
    "settings.open-folder",
    "help.key-sheet",
    "frame.keys.back",
    "app.diagnostics",
    "app.open-log-folder",
  ]) {
    await getCommand(id)?.run({ area: "main" });
  }
  expect(opened).toEqual([
    "settings",
    "palette",
    "shortcuts",
    "folder",
    "sheet",
    "back",
    "diagnostics",
    "logs",
  ]);
});

test("the main menu has the settings items, then Exit, then the palette and New window", () => {
  registerAppCommands(openers());
  const items = menuEntries(listCommands(), "main", { area: "main" }, () => []);
  expect(items.map((e) => (e.kind === "item" ? e.title : "|"))).toEqual([
    "Settings",
    "Keyboard shortcuts",
    "Open the settings folder",
    "Keys in this window",
    "|",
    "Exit Files",
    "|",
    "Command palette",
    "New window",
  ]);
});

test("New window is in the main menu, beside the command palette", async () => {
  const opened: string[] = [];
  registerAppCommands(openers(opened));
  const command = getCommand("window.new");
  expect(command?.title).toBe("New window");
  expect(command?.menus).toEqual([
    { area: "main", group: "palette", order: 121 },
  ]);
  await command?.run({ area: "main" });
  expect(opened).toEqual(["newWindow"]);
});
