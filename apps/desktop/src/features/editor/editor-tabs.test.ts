import { expect, test } from "bun:test";
import {
  closeTabs,
  keptTabs,
  stepTab,
  tabFor,
  unsavedAmong,
} from "./editor-tabs";

const tab = (path: string | null, isChanged = false, cursor = 0) => ({
  path,
  isChanged,
  cursor,
});

test("a file already open comes forward instead of opening twice", () => {
  const tabs = [tab(String.raw`C:\src\a.md`), tab(String.raw`C:\src\b.md`)];
  // Windows paths match whatever their case.
  expect(tabFor(tabs, String.raw`c:\SRC\B.md`)).toBe(1);
  expect(tabFor(tabs, String.raw`C:\src\c.md`)).toBe(-1);
  // A new text has no file, so nothing matches it.
  expect(tabFor([tab(null)], String.raw`C:\src\a.md`)).toBe(-1);
});

test("closing a tab shows its right neighbour, or the left one at the end", () => {
  const [a, b, c] = [tab("a"), tab("b"), tab("c")];
  const tabs = [a, b, c];
  expect(closeTabs(tabs, 1, "this")).toEqual({ tabs: [a, c], active: 1 });
  expect(closeTabs(tabs, 2, "this")).toEqual({ tabs: [a, b], active: 1 });
  expect(closeTabs([a], 0, "this")).toEqual({ tabs: [], active: -1 });
});

test("close the others and close those to the right keep the active tab", () => {
  const [a, b, c, d] = [tab("a"), tab("b"), tab("c"), tab("d")];
  const tabs = [a, b, c, d];
  expect(closeTabs(tabs, 1, "others")).toEqual({ tabs: [b], active: 0 });
  expect(closeTabs(tabs, 1, "right")).toEqual({ tabs: [a, b], active: 1 });
});

test("tab switching wraps around both ways", () => {
  expect(stepTab(2, 3, 1)).toBe(0);
  expect(stepTab(0, 3, -1)).toBe(2);
  expect(stepTab(1, 3, 1)).toBe(2);
  expect(stepTab(-1, 0, 1)).toBe(-1);
});

test("closing asks first about the tabs it would close with unsaved changes", () => {
  const tabs = [tab("a", true), tab("b"), tab("c", true)];
  expect(unsavedAmong(tabs, 1, "this")).toEqual([]);
  expect(unsavedAmong(tabs, 1, "others")).toEqual([0, 2]);
  expect(unsavedAmong(tabs, 0, "right")).toEqual([2]);
  expect(unsavedAmong(tabs, 0, "all")).toEqual([0, 2]);
});

test("only tabs with a file reopen next launch, each with its cursor", () => {
  const tabs = [
    tab(String.raw`C:\src\notes.md`, false, 1204),
    tab(null, true, 5),
    tab(String.raw`D:\logs\today.log`),
  ];
  expect(keptTabs(tabs)).toEqual([
    { path: String.raw`C:\src\notes.md`, cursor: 1204 },
    { path: String.raw`D:\logs\today.log`, cursor: 0 },
  ]);
});
