import { beforeEach, expect, test } from "bun:test";
import { buildKeymap } from "../../commands/keymap";
import { formatSequence, parseSequence } from "../../commands/keys";
import {
  getCommand,
  listCommands,
  resetRegistryForTests,
} from "../../commands/registry";
import { type JsonTreeControls, registerJsonTreeCommands } from "./json-keys";

let calls: string[] = [];
beforeEach(() => {
  resetRegistryForTests();
  calls = [];
  const controls = new Proxy({} as JsonTreeControls, {
    get:
      (_target, name) =>
      (...args: unknown[]) => {
        calls.push([String(name), ...args.map(String)].join(" "));
      },
  });
  registerJsonTreeCommands(controls);
});

const lookup = (keys: string) =>
  buildKeymap(listCommands(), {}).lookup(
    "jsontree",
    formatSequence(parseSequence(keys)),
  );

test("vim_sequences_map_to_actions", () => {
  expect(lookup("D D")).toBe("jsontree.remove");
  expect(lookup("Y Y")).toBe("jsontree.copy-node");
  expect(lookup("Z Shift+R")).toBe("jsontree.expand-all");
  void getCommand("jsontree.remove")?.run({ area: "jsontree" });
  void getCommand("jsontree.expand-all")?.run({ area: "jsontree" });
  expect(calls).toEqual(["remove", "fold open-all"]);
});

test("every JSON-tree key Part II lists has its action", () => {
  const want: [string, string][] = [
    ["Enter", "jsontree.open-value"],
    ["I", "jsontree.edit"],
    ["R", "jsontree.rename"],
    ["F2", "jsontree.rename"],
    ["O", "jsontree.add-after"],
    ["Insert", "jsontree.add-after"],
    ["Shift+O", "jsontree.add-before"],
    ["P", "jsontree.paste"],
    ["Ctrl+V", "jsontree.paste"],
    ["Shift+P", "jsontree.paste-before"],
    ["Ctrl+C", "jsontree.copy-node"],
    ["Y M", "jsontree.copy-member"],
    ["Y K", "jsontree.copy-key"],
    ["Shift+Y", "jsontree.copy-path"],
    ["Shift+K", "jsontree.move-up"],
    ["Alt+Up", "jsontree.move-up"],
    ["Shift+J", "jsontree.move-down"],
    ["Alt+Down", "jsontree.move-down"],
    ["Del", "jsontree.remove"],
    ["U", "jsontree.undo"],
    ["Ctrl+Z", "jsontree.undo"],
    ["Ctrl+R", "jsontree.redo"],
    ["Ctrl+Y", "jsontree.redo"],
    ["Shift+V", "jsontree.select-line"],
    ["Ctrl+A", "jsontree.select-all"],
    ["Shift+Up", "jsontree.extend-up"],
    ["Shift+Down", "jsontree.extend-down"],
    ["Esc", "jsontree.deselect"],
    ["Space", "jsontree.toggle"],
    ["Z A", "jsontree.toggle"],
    ["Z O", "jsontree.expand"],
    ["Z C", "jsontree.collapse"],
    ["Z Shift+O", "jsontree.expand-below"],
    ["Shift+Right", "jsontree.expand-below"],
    ["Z Shift+C", "jsontree.collapse-below"],
    ["Shift+Left", "jsontree.collapse-below"],
    ["Z Shift+M", "jsontree.collapse-all"],
    ["[ V", "jsontree.previous-value"],
    ["Up", "jsontree.up"],
    ["Down", "jsontree.down"],
  ];
  for (const [keys, id] of want) {
    expect(`${keys} ${lookup(keys)}`).toBe(`${keys} ${id}`);
  }
});
