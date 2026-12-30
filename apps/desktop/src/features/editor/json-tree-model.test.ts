import { expect, test } from "bun:test";
import {
  addChange,
  type Change,
  copyText,
  flattenJson,
  labelOf,
  moveChange,
  pathAt,
  removeChange,
  renameChange,
  valueChange,
} from "./json-tree-model";

const doc =
  '{\n  "name": "files",\n  "items": [1, {"k": true}, 3],\n  "nested": {"a": null}\n}\n';
const apply = (text: string, change: Change) =>
  text.slice(0, change.from) + change.insert + text.slice(change.to);
const rowsOf = (text: string, open: string[] = [], isLines = false) =>
  flattenJson(text, isLines, new Set(open));

test("an element shows its key count, and open containers their children", () => {
  const top = rowsOf(doc);
  expect(top.map(labelOf)).toEqual([
    'name: "files"',
    "items: [...] 3 items",
    "nested: {...} 1 key",
  ]);
  const open = rowsOf(doc, ["items", "items.1"]);
  expect(open.map((r) => `${r.depth} ${labelOf(r)} @${r.path}`)).toEqual([
    '0 name: "files" @name',
    "0 items: [...] 3 items @items",
    "1 [0]: 1 @items.0",
    "1 [1]: {...} 1 key @items.1",
    "2 k: true @items.1.k",
    "1 [2]: 3 @items.2",
    "0 nested: {...} 1 key @nested",
  ]);
});

test("JSONL records are the top level, each path starting with its number", () => {
  const lines = '{"a":1}\n\n{"b":{"c":2}}\n';
  const rows = rowsOf(lines, ["1", "1.b"], true);
  expect(rows.map((r) => `${labelOf(r)} @${r.path}`)).toEqual([
    "[0]: {...} 1 key @0",
    "[1]: {...} 1 key @1",
    "b: {...} 1 key @1.b",
    "c: 2 @1.b.c",
  ]);
});

const row = (text: string, path: string, open: string[] = []) => {
  const found = rowsOf(text, open).find((r) => r.path === path);
  if (found === undefined) throw new Error(`no row ${path}`);
  return found;
};

test("removing a member takes its comma with it, first, middle or last", () => {
  const open = ["items"];
  expect(apply(doc, removeChange(doc, row(doc, "items.0", open)))).toBe(
    '{\n  "name": "files",\n  "items": [{"k": true}, 3],\n  "nested": {"a": null}\n}\n',
  );
  expect(apply(doc, removeChange(doc, row(doc, "items.2", open)))).toBe(
    '{\n  "name": "files",\n  "items": [1, {"k": true}],\n  "nested": {"a": null}\n}\n',
  );
  expect(apply(doc, removeChange(doc, row(doc, "nested")))).toBe(
    '{\n  "name": "files",\n  "items": [1, {"k": true}, 3]\n}\n',
  );
  // The only member of an object leaves it empty.
  expect(apply(doc, removeChange(doc, row(doc, "nested.a", ["nested"])))).toBe(
    '{\n  "name": "files",\n  "items": [1, {"k": true}, 3],\n  "nested": {}\n}\n',
  );
});

test("adding after or before puts a new member beside the row", () => {
  expect(
    apply(doc, addChange(doc, row(doc, "items.0", ["items"]), "after")),
  ).toBe(
    '{\n  "name": "files",\n  "items": [1, null, {"k": true}, 3],\n  "nested": {"a": null}\n}\n',
  );
  expect(apply(doc, addChange(doc, row(doc, "name"), "before"))).toBe(
    '{\n  "": null, "name": "files",\n  "items": [1, {"k": true}, 3],\n  "nested": {"a": null}\n}\n',
  );
});

test("moving swaps a member with its neighbour", () => {
  const changes = moveChange(doc, row(doc, "items.1", ["items"]), 1);
  expect(changes).not.toBeNull();
  let text = doc;
  for (const change of [...(changes ?? [])].sort((a, b) => b.from - a.from)) {
    text = apply(text, change);
  }
  expect(text).toBe(
    '{\n  "name": "files",\n  "items": [1, 3, {"k": true}],\n  "nested": {"a": null}\n}\n',
  );
  // The last can't go further down.
  expect(moveChange(doc, row(doc, "items.2", ["items"]), 1)).toBeNull();
});

test("a key is renamed and a value replaced, as valid JSON only", () => {
  expect(apply(doc, renameChange(row(doc, "name"), 'ti"tle'))).toContain(
    '"ti\\"tle": "files"',
  );
  expect(
    apply(doc, valueChange(row(doc, "name"), "[1, 2]") as Change),
  ).toContain('"name": [1, 2]');
  expect(valueChange(row(doc, "name"), "{broken")).toBeNull();
});

test("Ctrl+Shift+C in the text copies the path of the node at the cursor", () => {
  expect(pathAt(doc, false, doc.indexOf("true"))).toBe("items.1.k");
  expect(pathAt(doc, false, doc.indexOf('"name"') + 2)).toBe("name");
  expect(pathAt(doc, false, doc.indexOf("[1,") + 1)).toBe("items.0");
  expect(pathAt(doc, false, 0)).toBeNull();
  const lines = '{"a":1}\n{"b":{"c":2}}\n';
  expect(pathAt(lines, true, lines.indexOf("2"))).toBe("1.b.c");
});

test("copying gives the node, the member, the key or the path", () => {
  const k = row(doc, "items.1.k", ["items", "items.1"]);
  expect(copyText(doc, k, "node")).toBe("true");
  expect(copyText(doc, k, "member")).toBe('"k": true');
  expect(copyText(doc, k, "key")).toBe("k");
  expect(copyText(doc, k, "path")).toBe("items.1.k");
});
