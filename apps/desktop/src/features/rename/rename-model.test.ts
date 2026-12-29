import { expect, test } from "bun:test";
import type { RenamePlan } from "../../bindings";
import {
  addRule,
  countsLine,
  firstRows,
  outcomeText,
  readsAgainAfterRenaming,
  removeRule,
  renamedCount,
  rulesOf,
  setFind,
  setPattern,
  startOnce,
} from "./rename-model";

test("a dialog starts its batch once: a second Enter before the first answers does nothing", () => {
  const starter = startOnce();
  expect(starter.begin()).toBe(true);
  // A swap run twice would swap back.
  expect(starter.begin()).toBe(false);
  // Refused (a rule broke, nothing to rename): it may try again.
  starter.refused();
  expect(starter.begin()).toBe(true);
});

test("search results read again once a batch renamed in them ends; folders follow by themselves", () => {
  expect(readsAgainAfterRenaming("search://3")).toBe(true);
  expect(readsAgainAfterRenaming(String.raw`C:\Users\u\Documents`)).toBe(false);
});

test("a new dialog starts with Part II's pattern and the default find", () => {
  expect(rulesOf(firstRows())).toEqual([
    { find: "^(.+?)[ _-]+(.+)$", pattern: "{1} - {2}.{ext}" },
  ]);
});

test("rules are added, edited and removed by their own ids", () => {
  const two = addRule(firstRows());
  expect(two.map((r) => r.id)).toEqual([1, 2]);
  // An added rule keeps every name until it is changed.
  expect(rulesOf(two)[1]).toEqual({ find: null, pattern: "{name}.{ext}" });
  const edited = setPattern(setFind(two, 2, "^IMG"), 2, "{n:3}.{ext}");
  expect(rulesOf(edited)[1]).toEqual({ find: "^IMG", pattern: "{n:3}.{ext}" });
  // An empty find means every name.
  expect(rulesOf(setFind(edited, 2, ""))[1]?.find).toBeNull();
  const one = removeRule(edited, 1);
  expect(one.map((r) => r.id)).toEqual([2]);
  // A rule added after a removal takes a new id, not a used one.
  expect(addRule(one).map((r) => r.id)).toEqual([2, 3]);
});

const plan: RenamePlan = {
  outcomes: [
    { kind: "renamed", name: "foo - bar.txt" },
    { kind: "unchanged" },
    { kind: "skipped", reason: "“b.txt” is already there." },
    { kind: "renamed", name: "x - y.md" },
  ],
  unchanged: 1,
  skipped: 1,
};

test("the preview counts what renames, what stays and what is skipped", () => {
  expect(renamedCount(plan)).toBe(2);
  expect(countsLine(plan)).toBe("2 to rename, 1 unchanged, 1 skipped");
});

test("each preview row says its new name, that it stays, or why it is skipped", () => {
  expect(plan.outcomes.map(outcomeText)).toEqual([
    { text: "foo - bar.txt", isSkipped: false },
    { text: "unchanged", isSkipped: false },
    { text: "skipped: “b.txt” is already there.", isSkipped: true },
    { text: "x - y.md", isSkipped: false },
  ]);
});
