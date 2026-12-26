import { expect, test } from "bun:test";
import type {
  WindowLayoutDto_Deserialize,
  WindowLayoutDto_Serialize,
} from "../../bindings";
import { defaultLayout, type Layout, layoutReducer } from "./layout-model";
import {
  changeLayout,
  newWindowTab,
  type WindowTab,
  type WindowTabs,
  windowTabsFromDto,
  windowTabsReducer,
  windowTabsToDto,
  windowTabTitle,
} from "./window-tabs-model";

const HOME = "C:\\Users\\u";

/** A window tab whose left pane shows `place`. */
function tabAt(key: number, place: string): WindowTab {
  const layout = defaultLayout(HOME);
  const [left, right] = layout.panes;
  const first = left?.tabs[0];
  if (left === undefined || right === undefined || first === undefined) {
    throw new Error("two panes, each with a tab");
  }
  return {
    key,
    layout: {
      ...layout,
      panes: [{ ...left, tabs: [{ ...first, place }] }, right],
    },
  };
}

function windowOf(places: string[], active = 0): WindowTabs {
  return { tabs: places.map((p, i) => tabAt(100 + i, p)), active };
}

const placesOf = (s: WindowTabs) =>
  s.tabs.map((t) => t.layout.panes[0]?.tabs[0]?.place);

/** What Rust gives back: what it was sent, with every field filled in. */
const fromRust = (sent: WindowLayoutDto_Deserialize) =>
  sent as WindowLayoutDto_Serialize;

test("a new window tab opens after the shown one and is shown", () => {
  const s = windowOf(["C:\\a", "C:\\b", "C:\\c"], 1);
  const next = windowTabsReducer(s, {
    type: "insert",
    tab: tabAt(9, "D:\\new"),
  });
  expect(placesOf(next)).toEqual(["C:\\a", "C:\\b", "D:\\new", "C:\\c"]);
  expect(next.active).toBe(2);
});

test("a new window tab starts on the folders the panes show, one tab each", () => {
  let n = 500;
  const from: Layout = {
    ...tabAt(1, "C:\\src").layout,
    frame: { source: 1, split: 0.3, tree: false },
  };
  const made = newWindowTab(from, () => ++n);
  expect(made.key).toBe(501);
  expect(made.layout.frame).toEqual({ source: 1, split: 0.3, tree: false });
  expect(made.layout.panes.map((p) => p.tabs.map((t) => t.place))).toEqual([
    ["C:\\src"],
    [HOME],
  ]);
  expect(made.layout.panes.map((p) => p.tabs[0]?.key)).toEqual([502, 503]);
});

test("closing the shown window tab shows its right neighbour, else its left", () => {
  const s = windowOf(["C:\\a", "C:\\b", "C:\\c"], 1);
  const closed = windowTabsReducer(s, { type: "close", index: 1 });
  expect(placesOf(closed)).toEqual(["C:\\a", "C:\\c"]);
  expect(closed.active).toBe(1);
  const lastClosed = windowTabsReducer(
    { ...closed, active: 1 },
    { type: "close", index: 1 },
  );
  expect(lastClosed.active).toBe(0);
  const otherClosed = windowTabsReducer(s, { type: "close", index: 0 });
  expect(placesOf(otherClosed)).toEqual(["C:\\b", "C:\\c"]);
  expect(otherClosed.active).toBe(0);
});

test("the last window tab stays: it can't be closed or torn off", () => {
  const s = windowOf(["C:\\a"]);
  expect(windowTabsReducer(s, { type: "close", index: 0 })).toBe(s);
  expect(windowTabsReducer(s, { type: "take", key: 100 })).toBe(s);
  expect(windowTabsReducer(s, { type: "closeOthers", index: 0 })).toBe(s);
});

test("closing the others keeps only that window tab, shown", () => {
  const s = windowOf(["C:\\a", "C:\\b", "C:\\c"], 0);
  const kept = windowTabsReducer(s, { type: "closeOthers", index: 2 });
  expect(placesOf(kept)).toEqual(["C:\\c"]);
  expect(kept.active).toBe(0);
});

test("a window tab torn off into a new window leaves by its key", () => {
  const s = windowOf(["C:\\a", "C:\\b", "C:\\c"], 2);
  const left = windowTabsReducer(s, { type: "take", key: 101 });
  expect(placesOf(left)).toEqual(["C:\\a", "C:\\c"]);
  expect(left.active).toBe(1);
  expect(windowTabsReducer(s, { type: "take", key: 7 })).toBe(s);
});

test("next and previous go round; activating the shown one changes nothing", () => {
  const s = windowOf(["C:\\a", "C:\\b", "C:\\c"], 2);
  expect(windowTabsReducer(s, { type: "next" }).active).toBe(0);
  expect(windowTabsReducer(s, { type: "previous" }).active).toBe(1);
  expect(windowTabsReducer(s, { type: "activate", index: 2 })).toBe(s);
  expect(windowTabsReducer(s, { type: "activate", index: 9 })).toBe(s);
  expect(windowTabsReducer(s, { type: "activate", index: 0 }).active).toBe(0);
});

test("moving a window tab keeps the shown one shown", () => {
  const s = windowOf(["C:\\a", "C:\\b", "C:\\c"], 0);
  const right = windowTabsReducer(s, { type: "move", index: 0, by: 1 });
  expect(placesOf(right)).toEqual(["C:\\b", "C:\\a", "C:\\c"]);
  expect(right.active).toBe(1);
  expect(windowTabsReducer(s, { type: "move", index: 0, by: -1 })).toBe(s);
  // A drag counts places in the row as it was: to 3 is after the last tab.
  const dragged = windowTabsReducer(s, { type: "moveTo", index: 0, to: 3 });
  expect(placesOf(dragged)).toEqual(["C:\\b", "C:\\c", "C:\\a"]);
  expect(dragged.active).toBe(2);
  const shownStays = windowTabsReducer(
    { ...s, active: 2 },
    { type: "moveTo", index: 0, to: 2 },
  );
  expect(placesOf(shownStays)).toEqual(["C:\\b", "C:\\a", "C:\\c"]);
  expect(shownStays.active).toBe(2);
});

test("a frame change reaches only its own window tab", () => {
  const s = windowOf(["C:\\a", "C:\\b"], 0);
  const changed = changeLayout(s, 101, (l) =>
    layoutReducer(l, { type: "split", value: 0.25 }),
  );
  expect(changed.tabs[1]?.layout.frame.split).toBe(0.25);
  expect(changed.tabs[0]).toBe(s.tabs[0]);
  expect(changeLayout(s, 101, (l) => l)).toBe(s);
  expect(changeLayout(s, 7, (l) => ({ ...l }))).toBe(s);
});

test("a window tab is named after its source pane's folder", () => {
  const tab = tabAt(1, "C:\\src\\files");
  expect(windowTabTitle(tab.layout)).toBe("files");
  const right = { ...tab.layout, frame: { ...tab.layout.frame, source: 1 } };
  expect(windowTabTitle(right)).toBe("u");
});

test("saved window tabs load; nothing saved opens one at home; a bad index shows the first", () => {
  const saved = fromRust(windowTabsToDto(windowOf(["C:\\a", "D:\\b"], 1)));
  const loaded = windowTabsFromDto(saved, HOME);
  expect(placesOf(loaded)).toEqual(["C:\\a", "D:\\b"]);
  expect(loaded.active).toBe(1);
  expect(new Set(loaded.tabs.map((t) => t.key)).size).toBe(2);
  const empty = windowTabsFromDto({ tabs: [], active: 0 }, HOME);
  expect(placesOf(empty)).toEqual([HOME]);
  expect(windowTabsFromDto({ ...saved, active: 5 }, HOME).active).toBe(0);
});

test("the saved form keeps every window tab, its panes and the one shown", () => {
  const dto = windowTabsToDto(windowOf(["C:\\a", "D:\\b"], 1));
  expect(dto.active).toBe(1);
  expect(dto.tabs).toHaveLength(2);
  expect(dto.tabs[1]?.panes[0]?.tab?.[0]?.place).toBe("D:\\b");
  expect(dto.tabs[0]?.frame).toEqual({ source: 0, split: 0.5, tree: true });
});
