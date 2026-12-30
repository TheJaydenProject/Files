import { expect, test } from "bun:test";
import {
  closeTabs,
  type KeptSession,
  keptTabs,
  sessionKeeper,
  stepTab,
  tabFor,
  unsavedAmong,
} from "./editor-tabs";

/** Timers that run when the test says how much time went by. */
function fakeTimers() {
  let now = 0;
  let next = 1;
  const waiting = new Map<number, { at: number; run: () => void }>();
  return {
    set: (run: () => void, ms: number) => {
      waiting.set(next, { at: now + ms, run });
      return next++;
    },
    clear: (id: number) => {
      waiting.delete(id);
    },
    pass: (ms: number) => {
      now += ms;
      for (const [id, timer] of [...waiting]) {
        if (timer.at <= now) {
          waiting.delete(id);
          timer.run();
        }
      }
    },
  };
}

test("the kept session waits for the restore, and cursor moves are written seldom", () => {
  const timers = fakeTimers();
  const written: KeptSession[] = [];
  const keeper = sessionKeeper((kept) => written.push(kept), timers);
  const session = (cursor: number, paths = ["C:\\a.txt"]): KeptSession => ({
    tree: false,
    tree_width: 240,
    tab: paths.map((path) => ({ path, cursor })),
  });
  // While the tabs of last time are opening, the window's empty list isn't written.
  keeper.change({ ...session(0), tab: [] });
  timers.pass(10_000);
  expect(written).toEqual([]);
  keeper.change(session(0));
  keeper.restored();
  timers.pass(1000);
  expect(written).toEqual([session(0)]);
  // A cursor that moved is written after a while, once, however often it moves.
  keeper.change(session(5));
  timers.pass(1000);
  keeper.change(session(9));
  timers.pass(1000);
  expect(written).toHaveLength(1);
  timers.pass(5000);
  expect(written).toEqual([session(0), session(9)]);
  // A tab opened or closed is written soon.
  keeper.change(session(9, ["C:\\a.txt", "C:\\b.txt"]));
  timers.pass(1000);
  expect(written).toHaveLength(3);
  // Nothing new: nothing written. Something waiting goes at once when the window goes.
  keeper.change(session(9, ["C:\\a.txt", "C:\\b.txt"]));
  keeper.flush();
  expect(written).toHaveLength(3);
  keeper.change(session(1, ["C:\\a.txt", "C:\\b.txt"]));
  keeper.flush();
  expect(written.at(-1)).toEqual(session(1, ["C:\\a.txt", "C:\\b.txt"]));
  timers.pass(10_000);
  expect(written).toHaveLength(4);
});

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
