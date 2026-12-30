import { expect, test } from "bun:test";
import {
  CLOSED_LIMIT,
  newTab,
  type PaneTabs,
  type TabAction,
  tabsReducer,
  tabTitle,
} from "./tabs-model";

const HOME = "C:\\Users\\u";
let lastKey = 100;
const key = () => ++lastKey;

function p(...places: string[]): PaneTabs {
  return {
    tabs: places.map((place, i) => ({ ...newTab(place), key: i + 1 })),
    active: 0,
    closed: [],
  };
}
const run = (s: PaneTabs, a: TabAction) => tabsReducer(s, a, HOME);
const places = (s: PaneTabs) => s.tabs.map((t) => t.place);

test("new tab opens the current folder", () => {
  expect(places(run(p("C:\\a"), { type: "new", key: key() }))).toEqual([
    "C:\\a",
    "C:\\a",
  ]);
});

test("a new tab goes right after the current one and is shown", () => {
  const s = run({ ...p("A", "B", "C"), active: 1 }, { type: "new", key: 7 });
  expect(places(s)).toEqual(["A", "B", "B", "C"]);
  expect(s.active).toBe(2);
  expect(s.tabs[2]?.key).toBe(7);
});

test("closing the last tab opens Home", () => {
  expect(
    run(p("C:\\a"), { type: "close", index: 0, key: key() }).tabs[0]?.place,
  ).toBe(HOME);
});

test("closing the shown tab shows its right neighbour, else its left", () => {
  const middle = run(
    { ...p("A", "B", "C"), active: 1 },
    {
      type: "close",
      index: 1,
      key: key(),
    },
  );
  expect(middle.tabs[middle.active]?.place).toBe("C");
  const last = run(
    { ...p("A", "B", "C"), active: 2 },
    {
      type: "close",
      index: 2,
      key: key(),
    },
  );
  expect(last.tabs[last.active]?.place).toBe("B");
});

test("closing a tab left of the shown one keeps the same tab shown", () => {
  const s = run(
    { ...p("A", "B", "C"), active: 2 },
    {
      type: "close",
      index: 0,
      key: key(),
    },
  );
  expect(s.tabs[s.active]?.place).toBe("C");
});

test("reopen restores the last closed tab", () => {
  const closed = run(p("A", "B", "C"), { type: "close", index: 1, key: key() });
  const back = run(closed, { type: "reopen", key: 9 });
  expect(places(back)).toEqual(["A", "B", "C"]);
  expect(back.active).toBe(1);
  // A reopened tab is a new tab: its old listing was closed with it.
  expect(back.tabs[1]?.key).toBe(9);
  expect(run(back, { type: "reopen", key: key() })).toBe(back);
});

test("the closed-tab list keeps the last 20", () => {
  let s = p(...Array.from({ length: 25 }, (_, i) => `T${i}`));
  for (let i = 0; i < 24; i++)
    s = run(s, { type: "close", index: 0, key: key() });
  expect(s.closed.length).toBe(CLOSED_LIMIT);
  expect(s.closed.at(-1)?.tab.place).toBe("T23");
});

test("Ctrl+9 jumps to the last tab", () => {
  expect(run(p("1", "2", "3", "4", "5"), { type: "jump", n: 9 }).active).toBe(
    4,
  );
  expect(run(p("1", "2", "3", "4", "5"), { type: "jump", n: 2 }).active).toBe(
    1,
  );
});

test("Ctrl+N past the last tab does nothing", () => {
  const s = p("1", "2");
  expect(run(s, { type: "jump", n: 5 })).toBe(s);
});

test("close others / right / all", () => {
  const four = { ...p("A", "B", "C", "D"), active: 3 };
  const others = run(four, { type: "closeOthers", index: 1 });
  expect([places(others), others.active]).toEqual([["B"], 0]);
  const right = run(four, { type: "closeRight", index: 1 });
  expect([places(right), right.active]).toEqual([["A", "B"], 1]);
  expect(places(run(four, { type: "closeAll", key: key() }))).toEqual([HOME]);
  // Reopening them one by one rebuilds the row from the left.
  const once = run(right, { type: "reopen", key: key() });
  expect(places(once)).toEqual(["A", "B", "C"]);
  expect(places(run(once, { type: "reopen", key: key() }))).toEqual([
    "A",
    "B",
    "C",
    "D",
  ]);
  const backFromOthers = [1, 2, 3].reduce(
    (s) => run(s, { type: "reopen", key: key() }),
    others,
  );
  expect(places(backFromOthers)).toEqual(["A", "B", "C", "D"]);
});

test("next and previous wrap around", () => {
  const s = { ...p("A", "B", "C"), active: 2 };
  expect(run(s, { type: "next" }).active).toBe(0);
  expect(run({ ...s, active: 0 }, { type: "previous" }).active).toBe(2);
});

test("a moved tab stays shown and stops at the ends", () => {
  const s = run(
    { ...p("A", "B", "C"), active: 1 },
    {
      type: "move",
      index: 1,
      by: 1,
    },
  );
  expect([places(s), s.active]).toEqual([["A", "C", "B"], 2]);
  expect(run(s, { type: "move", index: 2, by: 1 })).toBe(s);
});

test("duplicate copies a tab next to it", () => {
  const s = run(p("A", "B"), { type: "duplicate", index: 0, key: 5 });
  expect([places(s), s.active, s.tabs[1]?.key]).toEqual([
    ["A", "A", "B"],
    1,
    5,
  ]);
});

test("navigating changes only the shown tab", () => {
  const s = run(
    { ...p("A", "B"), active: 1 },
    { type: "place", place: "D:\\" },
  );
  expect(places(s)).toEqual(["A", "D:\\"]);
});

test("a dragged tab lands where it is dropped", () => {
  const four = { ...p("A", "B", "C", "D"), active: 1 };
  // `to` counts places in the row as it was, before the tab left it.
  const forward = run(four, { type: "moveTo", index: 1, to: 4 });
  expect([places(forward), forward.active]).toEqual([["A", "C", "D", "B"], 3]);
  const back = run(four, { type: "moveTo", index: 3, to: 0 });
  expect([places(back), back.active]).toEqual([["D", "A", "B", "C"], 2]);
  // Dropped on either side of itself: nothing moves.
  expect(run(four, { type: "moveTo", index: 1, to: 1 })).toBe(four);
  expect(run(four, { type: "moveTo", index: 1, to: 2 })).toBe(four);
});

test("an arriving tab can land at a chosen place", () => {
  const arrived = run(p("X", "Y"), {
    type: "insert",
    tab: { ...newTab("A"), key: 1 },
    at: 0,
  });
  expect([places(arrived), arrived.active]).toEqual([["A", "X", "Y"], 0]);
});

test("a tab is titled by the last part of its folder", () => {
  expect(tabTitle("C:\\Users\\u\\Downloads")).toBe("Downloads");
  expect(tabTitle("C:\\Users\\u\\Downloads\\")).toBe("Downloads");
  expect(tabTitle("C:\\")).toBe("C:");
  expect(tabTitle("\\\\srv\\share")).toBe("share");
  expect(tabTitle("")).toBe("");
  expect(tabTitle("pc://This PC")).toBe("This PC");
  // Inside an archive: the folder, or at its top the archive's own name.
  expect(tabTitle(String.raw`zip://C:\x\a.zip|docs\deep`)).toBe("deep");
  expect(tabTitle(String.raw`zip://C:\x\a.zip|`)).toBe("a.zip");
  expect(tabTitle("bin://Recycle Bin")).toBe("Recycle Bin");
  expect(tabTitle("captures://Captures")).toBe("Captures");
  expect(tabTitle("books://Books")).toBe("Books");
});

test("a tab leaving for the other pane isn't remembered as closed", () => {
  const s = run(p("A", "B"), { type: "take", index: 0, key: key() });
  expect([places(s), s.closed.length]).toEqual([["B"], 0]);
  const arrived = run(p("X"), {
    type: "insert",
    tab: { ...newTab("A"), key: 1 },
  });
  expect([places(arrived), arrived.active]).toEqual([["X", "A"], 1]);
});
