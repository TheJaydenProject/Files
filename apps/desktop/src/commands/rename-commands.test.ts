import { beforeEach, expect, test } from "bun:test";
import { buildKeymap } from "./keymap";
import { formatSequence, parseSequence } from "./keys";
import { menuEntries } from "./menus";
import { getCommand, listCommands, resetRegistryForTests } from "./registry";
import { type RenameControls, registerRenameCommands } from "./rename-commands";

const CTX = { area: "main" as const };
let canRename = true;
let isRenaming = false;
const calls: string[] = [];
const controls: RenameControls = {
  canRename: () => canRename,
  open: () => calls.push("open"),
  isRenaming: () => isRenaming,
  stop: () => calls.push("stop"),
};

beforeEach(() => {
  resetRegistryForTests();
  canRename = true;
  isRenaming = false;
  calls.length = 0;
  registerRenameCommands(controls);
});

const items = () =>
  menuEntries(listCommands(), "main", CTX, () => []).flatMap((e) =>
    e.kind === "item" ? [`${e.title}${e.isEnabled ? "" : " (greyed)"}`] : [],
  );

test("Ctrl+M opens Rename by rules, from the main menu too", async () => {
  expect(items()).toEqual(["Rename by rules…"]);
  const keymap = buildKeymap(listCommands(), {});
  const id = keymap.lookup("main", formatSequence(parseSequence("Ctrl+M")));
  expect(id).toBe("rename.rules");
  await getCommand("rename.rules")?.run(CTX);
  expect(calls).toEqual(["open"]);
  // Nothing to rename: greyed.
  canRename = false;
  expect(items()).toEqual(["Rename by rules… (greyed)"]);
});

test("a running batch rename offers Stop renaming", async () => {
  isRenaming = true;
  expect(items()).toEqual(["Rename by rules…", "Stop renaming"]);
  await getCommand("rename.stop")?.run(CTX);
  expect(calls).toEqual(["stop"]);
});
