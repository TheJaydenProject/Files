import { expect, test } from "bun:test";
import {
  indentEdits,
  levelWidth,
  parseIndentWith,
  unitOf,
} from "./indent-model";

const settings = { expandtab: true, shiftwidth: 4, tabstop: 8 };

test("a found indent writes its unit; an unknown one leaves the settings'", () => {
  expect(unitOf({ kind: "spaces", width: 2 })).toBe("  ");
  expect(unitOf({ kind: "tabs" })).toBe("\t");
  expect(unitOf({ kind: "unknown" })).toBeNull();
});

test("a level's width: the file's spaces, a tab's stop, else the settings'", () => {
  expect(levelWidth("  ", settings)).toBe(2);
  expect(levelWidth("\t", settings)).toBe(8);
  expect(levelWidth(null, settings)).toBe(4);
  expect(levelWidth(null, { ...settings, expandtab: false })).toBe(8);
  // shiftwidth=0 follows tabstop, as in vim.
  expect(levelWidth(null, { ...settings, shiftwidth: 0 })).toBe(8);
});

test("Indent with… takes a number of spaces or tabs", () => {
  expect(parseIndentWith("2")).toEqual({ kind: "spaces", width: 2 });
  expect(parseIndentWith(" 4 spaces ")).toEqual({ kind: "spaces", width: 4 });
  expect(parseIndentWith("1 space")).toEqual({ kind: "spaces", width: 1 });
  expect(parseIndentWith("Tabs")).toEqual({ kind: "tabs" });
  expect(parseIndentWith("tab")).toEqual({ kind: "tabs" });
  expect(parseIndentWith("0")).toBeNull();
  expect(parseIndentWith("17")).toBeNull();
  expect(parseIndentWith("wide")).toBeNull();
});

test("only the indents that changed become edits", () => {
  expect(indentEdits("a\n\tb\n\t\tc", "a\n  b\n    c")).toEqual([
    { from: 2, to: 3, insert: "  " },
    { from: 5, to: 7, insert: "    " },
  ]);
  expect(indentEdits("same\n  x", "same\n  x")).toEqual([]);
});
