import { expect, test } from "bun:test";
import {
  addChange,
  type BigNode,
  bigTreeRows,
  type Change,
  copyText,
  flattenJson,
  jsonProblem,
  labelOf,
  levelsKey,
  levelsOf,
  moveChange,
  pasteChange,
  pathAt,
  removeRows,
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
  const removeOne = (path: string, open: string[] = []) => {
    const rows = rowsOf(doc, open);
    const i = rows.findIndex((r) => r.path === path);
    return apply(doc, removeRows(rows, i, i) as Change);
  };
  const open = ["items"];
  expect(removeOne("items.0", open)).toBe(
    '{\n  "name": "files",\n  "items": [{"k": true}, 3],\n  "nested": {"a": null}\n}\n',
  );
  expect(removeOne("items.2", open)).toBe(
    '{\n  "name": "files",\n  "items": [1, {"k": true}],\n  "nested": {"a": null}\n}\n',
  );
  expect(removeOne("nested")).toBe(
    '{\n  "name": "files",\n  "items": [1, {"k": true}, 3]\n}\n',
  );
  // The only member of an object leaves it empty.
  expect(removeOne("nested.a", ["nested"])).toBe(
    '{\n  "name": "files",\n  "items": [1, {"k": true}, 3],\n  "nested": {}\n}\n',
  );
});

test("removing several rows takes the cursor's siblings only, commas right", () => {
  const two = '{"a": [1, 2], "b": [3, 4]}';
  const rows = rowsOf(two, ["a", "b"]);
  const at = (path: string) => rows.findIndex((r) => r.path === path);
  // From a.1 to b.0, the cursor on b.0: only b.0 is one of its siblings.
  expect(apply(two, removeRows(rows, at("a.1"), at("b.0")) as Change)).toBe(
    '{"a": [1, 2], "b": [4]}',
  );
  // The other way round, the cursor on a.1.
  expect(apply(two, removeRows(rows, at("b.0"), at("a.1")) as Change)).toBe(
    '{"a": [1], "b": [3, 4]}',
  );
  // The last two of a list leave the first without a comma after it.
  const list = "[1, 2, 3]";
  const items = rowsOf(list);
  expect(apply(list, removeRows(items, 1, 2) as Change)).toBe("[1]");
  expect(apply(list, removeRows(items, 0, 1) as Change)).toBe("[3]");
  expect(apply(list, removeRows(items, 0, 2) as Change)).toBe("[]");
  // Records go as whole lines.
  const lines = '{"a":1}\n{"b":2}\n{"c":3}\n';
  const records = rowsOf(lines, [], true);
  expect(apply(lines, removeRows(records, 0, 1) as Change)).toBe('{"c":3}\n');
  expect(removeRows([], 0, 0)).toBeNull();
});

test("pasting on a JSONL record makes a line of its own", () => {
  const lines = '{"a":1}\n{"c":3}';
  const [first, last] = rowsOf(lines, [], true);
  if (first === undefined || last === undefined) throw new Error("no records");
  expect(apply(lines, pasteChange(lines, first, '{"b":2}', "after"))).toBe(
    '{"a":1}\n{"b":2}\n{"c":3}',
  );
  expect(apply(lines, pasteChange(lines, first, '{"b":2}', "before"))).toBe(
    '{"b":2}\n{"a":1}\n{"c":3}',
  );
  // After a last line with no line end, and a value copied over several lines.
  expect(
    apply(
      lines,
      pasteChange(lines, last, '{\n  "d": "x y",\n  "e": [1, 2]\n}', "after"),
    ),
  ).toBe('{"a":1}\n{"c":3}\n{"d":"x y","e":[1,2]}');
  // In an object or a list, beside the member as before.
  expect(
    apply(doc, pasteChange(doc, row(doc, "items.0", ["items"]), "7", "after")),
  ).toContain('"items": [1, 7, {"k": true}, 3]');
  expect(
    apply(doc, pasteChange(doc, row(doc, "name"), '"z": 0', "before")),
  ).toContain('{\n  "z": 0, "name": "files"');
});

test("only strict JSON is edited in the tree; the reason says why not", () => {
  expect(jsonProblem(doc, false)).toBeNull();
  expect(jsonProblem('\ufeff{"a": 1}', false)).toBeNull();
  expect(jsonProblem('{"a":1}\n\n{"b":2}\n', true)).toBeNull();
  for (const text of [
    '{\n  // a comment\n  "a": 1\n}',
    '{"a": 1, /* note */ "b": 2}',
    '{"a": [1, 2,],}',
    "{a: 1, 'b': 2}",
  ]) {
    expect(jsonProblem(text, false)).toContain("isn't strict JSON");
  }
  expect(jsonProblem('{"a":1}\n{"b":2,}\n', true)).toContain("line 2");
  // A commented file (tsconfig, VS Code settings) still shows its rows, read-only.
  const jsonc =
    '{\n  // the name\n  "name": "files", /* and } */ "list": [1, /* ] */ 2]\n}';
  expect(rowsOf(jsonc, ["list"]).map(labelOf)).toEqual([
    'name: "files"',
    "list: [...] 2 items",
    "[0]: 1",
    "[1]: 2",
  ]);
});

test("a big file's tree shows a page of children at a time, saying how many", () => {
  const node = (n: number, childCount: number | null = null): BigNode => ({
    node: n,
    key: `[${n}]`,
    kind: childCount === null ? "number" : "array",
    preview: childCount === null ? String(n) : "[...]",
    childCount,
  });
  const loaded = new Map<string, BigNode[]>([
    ["", [node(1, 3), node(2)]],
    ["1", [node(10), node(11)]],
  ]);
  const rows = bigTreeRows(loaded, new Set(["1"]), () => false);
  expect(
    rows.map((r) =>
      r.moreOf === undefined
        ? `${r.depth} ${r.key}`
        : `${r.depth} more of ${r.moreOf}: ${r.preview}`,
    ),
  ).toEqual([
    "0 [1]",
    "1 [10]",
    "1 [11]",
    "1 more of 1: 2 of 3 shown: Enter shows 5000 more",
    "0 [2]",
    "0 more of : 2 shown, more below: Enter shows 5000 more",
  ]);
  // Every child read: no row for more.
  expect(
    bigTreeRows(new Map([["", [node(2)]]]), new Set(), () => true).map(
      (r) => r.key,
    ),
  ).toEqual(["[2]"]);
  // Once Rust has counted the top level, its row says of how many.
  expect(
    bigTreeRows(new Map([["", [node(2)]]]), new Set(), () => false, 7).at(-1)
      ?.preview,
  ).toBe("1 of 7 shown: Enter shows 5000 more");
});

test("a big file's tree reads its top level even with nothing open", () => {
  expect(levelsOf(levelsKey(true, new Set()))).toEqual([""]);
  expect(levelsOf(levelsKey(true, new Set(["12"])))).toEqual(["", "12"]);
  expect(levelsOf(levelsKey(false, new Set(["12"])))).toEqual([]);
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
