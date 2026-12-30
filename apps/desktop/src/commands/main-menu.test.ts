import { expect, test } from "bun:test";
import { menuEntries } from "./menus";
import { type AllControls, registerAllCommands } from "./register-all";
import { listCommands, resetRegistryForTests } from "./registry";

/** Controls that do nothing, at any depth: the registry only needs them to exist. */
const inert: unknown = new Proxy(() => null, {
  get: () => inert,
  apply: () => null,
});

test("menu_items_follow_registry_order: the main menu in Part II's order and groups", () => {
  resetRegistryForTests();
  registerAllCommands(inert as AllControls);
  const items = menuEntries(
    listCommands(),
    "main",
    { area: "main" },
    () => [],
  ).map((e) => (e.kind === "item" ? e.title : "|"));
  expect(items).toEqual([
    "View",
    "Settings",
    "Keyboard shortcuts",
    "Open the settings folder",
    "Keys in this window",
    "|",
    "Admin mode",
    "Exit Files",
    "|",
    "Go to folder…",
    "Recent folders…",
    "|",
    "What is holding this?",
    "|",
    "Calculate folder sizes",
    "Calculate sizes of all folders",
    "Always show folder sizes on local disks",
    "Stop calculating folder sizes",
    "Disk usage",
    "Find duplicates…",
    "Compare the two panes…",
    "Sync the two panes…",
    "|",
    "Show or hide the terminal",
    "Open terminal here",
    "Open in text editor",
    "|",
    "Copy Files",
    "Move",
    "Copy to folder…",
    "Move to folder…",
    "Rename",
    "New Folder",
    "New…",
    "New text file",
    "Duplicate",
    "Delete",
    "Delete permanently…",
    "Finished jobs…",
    "|",
    "Command palette",
    "New window",
    "New window tab",
    "|",
    "Cut",
    "Copy",
    "Paste",
    "|",
    "Connect…",
    "Connections…",
    "Cache…",
    "|",
    "Rename by rules…",
    "Undo rename",
    // Shown here because the test's controls answer null, as Stop calculating is.
    "Stop renaming",
    "|",
    "Search names",
    "Search contents",
    "|",
    "Zoom the whole window in",
    "Zoom the whole window out",
  ]);
});
