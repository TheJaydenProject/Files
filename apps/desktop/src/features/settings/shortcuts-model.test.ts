import { expect, test } from "bun:test";
import { buildKeymap, type UserKeys } from "../../commands/keymap";
import type { Area, Command } from "../../commands/registry";
import {
  bindingFor,
  capturedKey,
  filterShortcutRows,
  keySheetRows,
  type ShortcutRow,
  shortcutRows,
} from "./shortcuts-model";

function command(
  id: string,
  title: string,
  keys: string[] = [],
  areas: Area[] = ["main"],
): Command {
  return { id, on: "window", areas, title, keys, run: () => {} };
}

const cmds = [
  command("palette.open", "Command palette", ["Ctrl+Shift+P", "Ctrl+K"]),
  command("settings.open", "Settings", ["Ctrl+,"]),
  command("app.exit", "Exit Files", ["Ctrl+Shift+Q"]),
  command("settings.keys", "Keyboard shortcuts"),
  command("frame.keys.back", "Keys back to the list", ["Esc"], ["settings"]),
];
const rowsFor = (userKeys: UserKeys) =>
  shortcutRows(cmds, buildKeymap(cmds, userKeys), userKeys);
const rowOf = (rows: readonly ShortcutRow[], id: string): ShortcutRow => {
  const row = rows.find((r) => r.id === id);
  if (row === undefined) throw new Error(`no row for ${id}`);
  return row;
};

test("bad_user_key_is_reported_not_fatal", () => {
  const userKeys = { "app.exit": "Ctrl+Banana" };
  const rows = shortcutRows(cmds, buildKeymap(cmds, userKeys), userKeys);
  const exit = rowOf(rows, "app.exit");
  expect(exit.note).toContain("Banana");
  // The line binds nothing, so the command keeps its own key.
  expect(exit.keys).toEqual([
    { keys: "Ctrl+Shift+Q", isUsed: true, isYours: false },
  ]);
});

test("conflict rows say which command wins", () => {
  // Between two lines of yours the first in the file wins (DESIGN 7.6).
  const rows = rowsFor({ "palette.open": "F2", "settings.open": "F2" });
  const settings = rowOf(rows, "settings.open");
  expect(settings.note).toBe("not used: also on Command palette");
  expect(settings.keys).toEqual([
    { keys: "Ctrl+,", isUsed: true, isYours: false },
    { keys: "F2", isUsed: false, isYours: true },
  ]);
  expect(rowOf(rows, "palette.open").note).toBeUndefined();
});

test("rows list every command by title, with your line and the keys that are yours", () => {
  const rows = rowsFor({ "app.exit": ["Ctrl+Q"] });
  expect(rows.map((r) => r.title)).toEqual([
    "Command palette",
    "Exit Files",
    "Keyboard shortcuts",
    "Keys back to the list",
    "Settings",
  ]);
  const exit = rowOf(rows, "app.exit");
  expect(exit.userKeys).toEqual(["Ctrl+Q"]);
  expect(exit.keys).toEqual([{ keys: "Ctrl+Q", isUsed: true, isYours: true }]);
  const keys = rowOf(rows, "settings.keys");
  expect([keys.keys, keys.userKeys]).toEqual([[], null]);
});

test("the filter finds a command by its title, id or key", () => {
  const rows = rowsFor({});
  const ids = (q: string) => filterShortcutRows(rows, q).map((r) => r.id);
  expect(ids("exit")).toEqual(["app.exit"]);
  expect(ids("ctrl+k")).toEqual(["palette.open"]);
  expect(ids("keys.back")).toEqual(["frame.keys.back"]);
  expect(ids("  ")).toHaveLength(rows.length);
});

test("Change sets just the key, Add puts it beside the others, No key and Reset", () => {
  const rows = rowsFor({ "settings.open": "F2" });
  const palette = rowOf(rows, "palette.open");
  expect(bindingFor(palette, { kind: "change", keys: "F3" })).toEqual({
    kind: "replace",
    keys: ["F3"],
  });
  expect(bindingFor(palette, { kind: "add", keys: "F3" })).toEqual({
    kind: "add",
    keys: "F3",
  });
  expect(bindingFor(palette, { kind: "add", keys: "Ctrl+K" })).toBeNull();
  expect(bindingFor(palette, { kind: "clear" })).toEqual({
    kind: "replace",
    keys: [],
  });
  expect(bindingFor(palette, { kind: "reset" })).toEqual({ kind: "reset" });
  // A line of yours already adds one key, and a string line holds only one (DESIGN
  // 7.6), so a second one writes the whole list.
  expect(
    bindingFor(rowOf(rows, "settings.open"), { kind: "add", keys: "F3" }),
  ).toEqual({ kind: "replace", keys: ["Ctrl+,", "F2", "F3"] });
});

test("the key sheet lists the area's commands that have keys there, by title", () => {
  const km = buildKeymap(cmds, { "settings.open": [] });
  expect(keySheetRows(cmds, km, "main")).toEqual([
    {
      id: "palette.open",
      title: "Command palette",
      keys: ["Ctrl+Shift+P", "Ctrl+K"],
    },
    { id: "app.exit", title: "Exit Files", keys: ["Ctrl+Shift+Q"] },
  ]);
});

test("a key still held from the press that started the wait isn't taken as the new key", () => {
  // Final review M-12: Enter on Change, held a moment, repeats.
  const press = (p: Partial<Parameters<typeof capturedKey>[0]>) =>
    capturedKey({
      key: "",
      code: "",
      ctrlKey: false,
      altKey: false,
      shiftKey: false,
      metaKey: false,
      isComposing: false,
      repeat: false,
      ...p,
    });
  expect(press({ key: "Enter", code: "Enter", repeat: true })).toBeNull();
  expect(press({ key: "Enter", code: "Enter" })).toBe("Enter");
  expect(press({ key: "Escape", code: "Escape" })).toBe("cancel");
  expect(press({ key: "Shift", code: "ShiftLeft", shiftKey: true })).toBeNull();
  expect(press({ key: "F8", code: "F8", ctrlKey: true, shiftKey: true })).toBe(
    "Ctrl+Shift+F8",
  );
});
