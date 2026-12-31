import { expect, test } from "bun:test";
import {
  defaultLayout,
  keepClosedTabs,
  type Layout,
  layoutFromDto,
  layoutReducer,
  layoutToDto,
  newTab,
  type PaneLayout,
} from "./layout-model";

const HOME = "C:\\Users\\u";
/** A saved tab at `place`, as a workspace keeps one. */
const tabAt = (place: string) => newTab(place);
const two: Layout = defaultLayout(HOME);

const shown = (p: PaneLayout | undefined) => p?.tabs[p.active]?.place;

test("Tab switches the source pane", () => {
  expect(layoutReducer(two, { type: "switchPane" }).frame.source).toBe(1);
});

test("split clamps to 0.15–0.85", () => {
  expect(layoutReducer(two, { type: "split", value: 0.99 }).frame.split).toBe(
    0.85,
  );
  expect(layoutReducer(two, { type: "split", value: 0.01 }).frame.split).toBe(
    0.15,
  );
});

test("opening a workspace keeps each pane's closed tabs and adds the ones it replaced", () => {
  // 13A fix X29 (review B-M8): Ctrl+Shift+T brings back the tabs a workspace replaced.
  const before = layoutFromDto(
    {
      frame: { source: 0, split: 0.5, tree: true },
      panes: [
        { tab: [{ ...tabAt("C:\\a") }, { ...tabAt("C:\\b") }], active: 1 },
        { tab: [{ ...tabAt("D:\\c") }], active: 0 },
      ],
    },
    HOME,
  );
  const withClosed: Layout = {
    ...before,
    panes: before.panes.map((p, i) =>
      i === 0 ? { ...p, closed: [{ tab: tabAt("C:\\old"), index: 0 }] } : p,
    ),
  };
  const next = layoutFromDto(
    {
      frame: { source: 1, split: 0.3, tree: false },
      panes: [{ tab: [tabAt("E:\\w")], active: 0 }],
    },
    HOME,
  );
  const opened = keepClosedTabs(withClosed, next);
  expect(opened.panes.map(shown)).toEqual(["E:\\w", HOME]);
  expect(opened.panes[0]?.closed.map((c) => [c.tab.place, c.index])).toEqual([
    ["C:\\old", 0],
    ["C:\\a", 0],
    ["C:\\b", 1],
  ]);
  expect(opened.panes[1]?.closed.map((c) => c.tab.place)).toEqual(["D:\\c"]);
});

test("a new layout opens two panes at home, split in the middle", () => {
  expect(two.panes.map(shown)).toEqual([HOME, HOME]);
  expect(two.frame).toEqual({ source: 0, split: 0.5, tree: true });
});

test("a tab keeps the sort it was given, for the next start", () => {
  const key = two.panes[0]?.tabs[0]?.key ?? -1;
  const sorted = layoutReducer(two, {
    type: "tabSort",
    key,
    sort: { field: "size", descending: true, foldersFirst: false },
  });
  const tab = sorted.panes[0]?.tabs[0];
  expect([tab?.sort, tab?.descending, tab?.folders_first]).toEqual([
    "size",
    true,
    false,
  ]);
  expect(sorted.panes[1]?.tabs[0]?.sort).toBe("name");
});

test("a tab keeps its zoom, for the next start", () => {
  const key = two.panes[1]?.tabs[0]?.key ?? -1;
  const zoomed = layoutReducer(two, { type: "tabZoom", key, zoom: 150 });
  expect(zoomed.panes[1]?.tabs[0]?.zoom).toBe(150);
  expect(zoomed.panes[0]?.tabs[0]?.zoom).toBe(100);
});

test("a new view starts at its own size, unless the pane keeps its zoom", () => {
  const key = two.panes[0]?.tabs[0]?.key ?? -1;
  const zoomed = layoutReducer(two, { type: "tabZoom", key, zoom: 200 });
  const tiles = layoutReducer(zoomed, { type: "tabView", key, view: "tiles" });
  expect([
    tiles.panes[0]?.tabs[0]?.view,
    tiles.panes[0]?.tabs[0]?.zoom,
  ]).toEqual(["tiles", 100]);
  const kept = layoutReducer(
    layoutReducer(zoomed, { type: "tabKeepZoom", key, on: true }),
    { type: "tabView", key, view: "large" },
  );
  expect(kept.panes[0]?.tabs[0]).toMatchObject({
    view: "large",
    zoom: 200,
    keep_zoom: true,
  });
  // The other pane's tab is untouched.
  expect(kept.panes[1]?.tabs[0]?.view).toBe("details");
});

test("a tab keeps its grouping", () => {
  const key = two.panes[0]?.tabs[0]?.key ?? -1;
  const grouped = layoutReducer(two, { type: "tabGroup", key, group: "size" });
  expect(grouped.panes[0]?.tabs[0]?.group).toBe("size");
  expect(grouped.panes[1]?.tabs[0]?.group).toBe("none");
});

test("a tab keeps the columns chosen for it", () => {
  const key = two.panes[1]?.tabs[0]?.key ?? -1;
  const chosen = layoutReducer(two, {
    type: "tabColumns",
    key,
    columns: ["name", "size", "dims"],
  });
  expect(chosen.panes[1]?.tabs[0]?.columns).toEqual(["name", "size", "dims"]);
  // A new tab's own: no Attr, which is off by default (the owner's choice).
  expect(chosen.panes[0]?.tabs[0]?.columns).toEqual([
    "name",
    "size",
    "type",
    "modified",
  ]);
});

test("F9 hides and shows the folder tree", () => {
  const hidden = layoutReducer(two, { type: "toggleTree" });
  expect(hidden.frame.tree).toBe(false);
  expect(layoutReducer(hidden, { type: "toggleTree" }).frame.tree).toBe(true);
});

test("a saved layout with no split opens in the middle", () => {
  const saved = { frame: { source: 1, split: null, tree: true }, panes: [] };
  expect(layoutFromDto(saved, HOME).frame.split).toBe(0.5);
});

test("a saved layout gets its missing pane and loses bad numbers", () => {
  const saved = {
    frame: { source: 7, split: 3, tree: false },
    panes: [{ tab: [newTab("D:\\")], active: 9 }],
  };
  const layout = layoutFromDto(saved, HOME);
  expect(layout.panes.map(shown)).toEqual(["D:\\", HOME]);
  expect(layout.frame).toEqual({ source: 0, split: 0.85, tree: false });
});

test("a pane saved with no tabs opens home", () => {
  const saved = {
    frame: { source: 0, split: 0.5, tree: true },
    panes: [
      { tab: [], active: 0 },
      { tab: [newTab("D:\\")], active: 0 },
    ],
  };
  expect(layoutFromDto(saved, HOME).panes.map(shown)).toEqual([HOME, "D:\\"]);
});

test("navigating changes the active tab's place", () => {
  const next = layoutReducer(two, { type: "place", pane: 1, place: "D:\\" });
  expect(next.panes.map(shown)).toEqual([HOME, "D:\\"]);
});

test("clicking into a pane makes it the source", () => {
  expect(layoutReducer(two, { type: "focusPane", pane: 1 }).frame.source).toBe(
    1,
  );
});

test("a change that changes nothing keeps the same layout", () => {
  expect(layoutReducer(two, { type: "focusPane", pane: 0 })).toBe(two);
  expect(layoutReducer(two, { type: "place", pane: 0, place: HOME })).toBe(two);
});

test("every tab gets its own key, saved or new", () => {
  const saved = {
    frame: { source: 0, split: 0.5, tree: true },
    panes: [{ tab: [newTab("A"), newTab("B")], active: 0 }],
  };
  const keys = layoutFromDto(saved, HOME).panes.flatMap((p) =>
    p.tabs.map((t) => t.key),
  );
  expect(new Set(keys).size).toBe(keys.length);
});

test("state.toml gets the tabs without their keys", () => {
  const dto = layoutToDto(two);
  expect(dto.panes[0]?.tab?.[0]).toEqual(newTab(HOME));
});

test("swapping the panes moves their tabs across and the source with them", () => {
  const right = layoutReducer(two, { type: "place", pane: 1, place: "D:\\" });
  const swapped = layoutReducer(right, { type: "swapPanes" });
  expect(swapped.panes.map(shown)).toEqual(["D:\\", HOME]);
  expect(swapped.frame.source).toBe(1);
  expect(swapped.panes[1]?.tabs[0]?.key).toBe(right.panes[0]?.tabs[0]?.key);
});

test("a place change reaches its own tab, shown or not", () => {
  const withTwo = layoutReducer(two, {
    type: "tabs",
    pane: 0,
    action: { type: "new", key: 601 },
  });
  // Tab 601 is shown; its neighbour (shown before) reports a new place.
  const hiddenKey = withTwo.panes[0]?.tabs[0]?.key ?? -1;
  const next = layoutReducer(withTwo, {
    type: "tabPlace",
    key: hiddenKey,
    place: "E:\\",
  });
  expect(next.panes[0]?.tabs.map((t) => t.place)).toEqual(["E:\\", HOME]);
  expect(
    layoutReducer(next, { type: "tabPlace", key: hiddenKey, place: "E:\\" }),
  ).toBe(next);
  expect(
    layoutReducer(next, { type: "tabPlace", key: 999, place: "F:\\" }),
  ).toBe(next);
});

test("a tab dragged to the other pane lands where it was dropped", () => {
  const withTwo = layoutReducer(two, {
    type: "tabs",
    pane: 0,
    action: { type: "new", key: 701 },
  });
  const moved = layoutReducer(withTwo, {
    type: "moveTab",
    pane: 0,
    index: 1,
    key: 702,
    to: 0,
  });
  expect(moved.panes[1]?.tabs.map((t) => t.key)[0]).toBe(701);
  expect(moved.panes[1]?.active).toBe(0);
});

test("a tab moved to the other pane keeps its key and is shown there", () => {
  const withTwo = layoutReducer(two, {
    type: "tabs",
    pane: 0,
    action: { type: "new", key: 501 },
  });
  const moved = layoutReducer(withTwo, {
    type: "moveTab",
    pane: 0,
    index: 1,
    key: 502,
  });
  expect(moved.panes[0]?.tabs.length).toBe(1);
  expect(moved.panes[1]?.tabs.map((t) => t.key)).toContain(501);
  expect(moved.panes[1]?.tabs[moved.panes[1]?.active ?? -1]?.key).toBe(501);
});
