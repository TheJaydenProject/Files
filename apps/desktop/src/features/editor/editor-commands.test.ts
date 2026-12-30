import { beforeEach, expect, test } from "bun:test";
import { buildKeymap } from "../../commands/keymap";
import { formatSequence, parseSequence } from "../../commands/keys";
import {
  getCommand,
  listCommands,
  resetRegistryForTests,
  titleOf,
} from "../../commands/registry";
import { type EditorControls, registerEditorCommands } from "./editor-commands";

/** Controls that note what was asked of them. */
function recorder() {
  const calls: string[] = [];
  const controls = new Proxy({} as EditorControls, {
    get:
      (_target, name) =>
      (...args: unknown[]) => {
        calls.push(
          args.length === 0
            ? String(name)
            : `${String(name)} ${args.join(" ")}`,
        );
        return false;
      },
  });
  return { calls, controls };
}

let calls: string[] = [];
beforeEach(() => {
  resetRegistryForTests();
  const made = recorder();
  calls = made.calls;
  registerEditorCommands(made.controls);
});

const keymap = () => buildKeymap(listCommands(), {});

test("F3 opens what is chosen in a pane in the text editor", () => {
  expect(keymap().lookup("main", "F3")).toBe("editor.edit");
  const edit = getCommand("editor.edit");
  expect(edit?.menus?.some((m) => m.area === "main")).toBe(true);
  expect(edit === undefined ? "" : titleOf(edit, { area: "main" })).toBe(
    "Open in text editor",
  );
  void edit?.run({ area: "main" });
  expect(calls).toEqual(["openChosen"]);
});

test("the editor's file and tab keys run its commands (Part II)", () => {
  const map = keymap();
  const want: [string, string][] = [
    ["Ctrl+S", "editor.save"],
    ["Ctrl+Shift+S", "editor.save-as"],
    ["F5", "editor.reload"],
    ["F4", "editor.insert-time"],
    ["Ctrl+W", "editor.close-tab"],
    ["Ctrl+F4", "editor.close-tab"],
    ["Ctrl+Shift+O", "editor.close-others"],
    ["Ctrl+Shift+W", "editor.close-right"],
    ["Ctrl+Tab", "editor.next-tab"],
    ["Ctrl+PageDown", "editor.next-tab"],
    ["Ctrl+Shift+Tab", "editor.previous-tab"],
    ["Ctrl+PageUp", "editor.previous-tab"],
    ["Alt+N", "editor.new"],
    ["Ctrl+O", "editor.open"],
    ["Ctrl+G", "editor.go-to"],
    ["Alt+F", "editor.follow"],
  ];
  for (const [keys, id] of want) {
    expect(`${keys} ${map.lookup("editor", keys)}`).toBe(`${keys} ${id}`);
  }
  // None of them works in the main window, whose keys mean other things there.
  expect(map.lookup("main", "Ctrl+S")).toBeUndefined();
});

test("every editor key Part II lists runs an editor command (parity rows)", async () => {
  const parity = Bun.TOML.parse(
    await Bun.file(
      new URL("../../../../../tests/parity.toml", import.meta.url),
    ).text(),
  ) as { key: { area: string; keys: string; slice: number }[] };
  const rows = parity.key.filter((r) => r.area === "editor");
  expect(rows.length).toBeGreaterThan(20);
  const map = keymap();
  const unbound = rows
    .filter(
      (r) =>
        map.lookup("editor", formatSequence(parseSequence(r.keys))) ===
        undefined,
    )
    .map((r) => r.keys);
  expect(unbound).toEqual([]);
});

test("the folder pane's keys and toggles act on the window", () => {
  const map = keymap();
  const want: [string, string][] = [
    ["Alt+E", "editor.folder-pane"],
    ["Alt+O", "editor.open-folder"],
    ["Ctrl+Shift+N", "editor.find-file"],
    ["Ctrl+Shift+F", "editor.search-folder"],
    ["Ctrl+H", "editor.hidden-files"],
    ["Ctrl+Shift+E", "editor.switch-focus"],
  ];
  for (const [keys, id] of want) {
    expect(`${keys} ${map.lookup("editor", keys)}`).toBe(`${keys} ${id}`);
  }
  void getCommand("editor.folder-pane")?.run({ area: "editor" });
  void getCommand("editor.switch-focus")?.run({ area: "editor" });
  expect(calls).toEqual(["togglePane", "switchFocus"]);
});

test("find, wrap, minimap, text size and the settings have their keys", () => {
  const map = keymap();
  const want: [string, string][] = [
    ["Ctrl+F", "editor.find"],
    ["F3", "editor.find-next"],
    ["Shift+F3", "editor.find-previous"],
    ["Alt+Z", "editor.wrap"],
    ["Alt+M", "editor.minimap"],
    ["Ctrl+,", "editor.settings"],
    ["Ctrl+=", "editor.text-bigger"],
    ["Ctrl+-", "editor.text-smaller"],
    ["Ctrl+0", "editor.text-reset"],
  ];
  for (const [keys, id] of want) {
    expect(`${keys} ${map.lookup("editor", keys)}`).toBe(`${keys} ${id}`);
  }
  void getCommand("editor.text-bigger")?.run({ area: "editor" });
  void getCommand("editor.wrap")?.run({ area: "editor" });
  expect(calls).toEqual(["textSize bigger", "toggleWrap"]);
});

test("the indentation commands are in the palette, for the text", () => {
  const titled = (id: string) => {
    const command = getCommand(id);
    return command === undefined
      ? `${id} missing`
      : `${titleOf(command, { area: "editor" })} ${command.areas.join(",")}`;
  };
  expect(
    [
      "editor.indent-to-spaces",
      "editor.indent-to-tabs",
      "editor.indent-with",
      "editor.expandtab",
    ].map(titled),
  ).toEqual([
    "Convert indentation to spaces editor",
    "Convert indentation to tabs editor",
    "Indent with… editor",
    "Indent with spaces editor",
  ]);
  void getCommand("editor.indent-to-tabs")?.run({ area: "editor" });
  void getCommand("editor.indent-with")?.run({ area: "editor" });
  void getCommand("editor.expandtab")?.run({ area: "editor" });
  expect(calls).toEqual([
    "convertIndent tabs",
    "indentWith",
    "toggleExpandtab",
  ]);
});

test("Save with encoding… is in the palette, for the text", () => {
  const command = getCommand("editor.save-with-encoding");
  expect(
    command === undefined
      ? "missing"
      : `${titleOf(command, { area: "editor" })} ${command.areas.join(",")}`,
  ).toBe("Save with encoding… editor");
  void command?.run({ area: "editor" });
  expect(calls).toEqual(["saveWithEncoding"]);
});

test("Reopen with encoding… is in the palette, for the text", () => {
  const command = getCommand("editor.reopen-with-encoding");
  expect(
    command === undefined
      ? "missing"
      : `${titleOf(command, { area: "editor" })} ${command.areas.join(",")}`,
  ).toBe("Reopen with encoding… editor");
  void command?.run({ area: "editor" });
  expect(calls).toEqual(["reopenWithEncoding"]);
});

test("Ctrl+Shift+P opens the editor's own palette in each of its areas", () => {
  const map = keymap();
  for (const area of ["editor", "bytes", "jsontree"] as const) {
    expect(`${area} ${map.lookup(area, "Ctrl+Shift+P")}`).toBe(
      `${area} editor.palette`,
    );
  }
  void getCommand("editor.palette")?.run({ area: "bytes" });
  expect(calls).toEqual(["openPalette"]);
});

test("the editor's commands act on the editor window", () => {
  for (const id of ["editor.save", "editor.next-tab", "editor.go-to"]) {
    void getCommand(id)?.run({ area: "editor" });
  }
  expect(calls).toEqual(["save false", "stepTab 1", "goTo"]);
});
