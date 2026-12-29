import { beforeEach, expect, test } from "bun:test";
import type { ViewId } from "../features/panes/views/views";
import { buildKeymap } from "./keymap";
import { menuEntries } from "./menus";
import {
  getCommand,
  listCommands,
  type MenuArea,
  resetRegistryForTests,
} from "./registry";
import { registerViewCommands, type ViewPaneControls } from "./view-commands";

const CTX = { area: "main" as const };
let view: ViewId | null = "details";
let zoom: number | null = 100;
let keepZoom: boolean | null = false;
const calls: string[] = [];
const pane: ViewPaneControls = {
  view: () => view,
  setView: (next) => {
    view = next;
    calls.push(`view ${next}`);
  },
  zoom: () => zoom,
  setZoom: (next) => {
    zoom = next;
    calls.push(`zoom ${next}`);
  },
  keepZoom: () => keepZoom,
  setKeepZoom: (on) => {
    keepZoom = on;
    calls.push(`keep ${on}`);
  },
  openMenu: (area: MenuArea) => calls.push(`menu ${area}`),
};

beforeEach(() => {
  resetRegistryForTests();
  view = "details";
  zoom = 100;
  keepZoom = false;
  calls.length = 0;
  registerViewCommands(pane);
});

const run = (id: string) => getCommand(id)?.run(CTX);
const titles = (area: MenuArea) =>
  menuEntries(listCommands(), area, CTX, () => []).flatMap((e) =>
    e.kind === "item" ? [e.title] : [],
  );

test("each view has its key, its id and an item in the View menu", () => {
  const km = buildKeymap(listCommands(), {});
  expect([km.invalid, km.conflicts]).toEqual([[], []]);
  expect(
    [1, 2, 3, 4, 5, 6, 7].map((n) => km.lookup("main", `Ctrl+Shift+${n}`)),
  ).toEqual([
    "frame.view.details",
    "frame.view.thumbnails",
    "frame.view.detailsThumbs",
    "frame.view.tiles",
    "frame.view.large",
    "frame.view.small",
    "frame.view.list",
  ]);
  expect(titles("view").slice(0, 7)).toEqual([
    "Details view",
    "Thumbnails view",
    "Details + Thumbnails view",
    "Tiles view",
    "Large Icons view",
    "Small Icons view",
    "List view",
  ]);
  run("frame.view.tiles");
  expect(calls).toEqual(["view tiles"]);
  // The view shown is ticked.
  const ticked = menuEntries(listCommands(), "view", CTX, () => []).flatMap(
    (e) => (e.kind === "item" && e.isOn === true ? [e.id] : []),
  );
  expect(ticked).toEqual(["frame.view.tiles"]);
});

test("View is a submenu of the main and pane menus; Sort By and Group By of View", () => {
  for (const area of ["main", "pane"] as const) {
    const item = menuEntries(listCommands(), area, CTX, () => []).find(
      (e) => e.kind === "item" && e.title === "View",
    );
    expect(item).toMatchObject({ submenu: "view" });
  }
  const view = menuEntries(listCommands(), "view", CTX, () => []);
  expect(
    view.flatMap((e) =>
      e.kind === "item" && e.submenu !== null ? [[e.title, e.submenu]] : [],
    ),
  ).toEqual([
    ["Sort By", "sort"],
    ["Group By", "group"],
  ]);
  // From the palette, View opens its menu at the cursor.
  run("frame.view-menu");
  expect(calls).toEqual(["menu view"]);
});

test("Larger and Smaller tiles step the pane's zoom; Keep the pane's zoom toggles", () => {
  expect(titles("pane")).toEqual(
    expect.arrayContaining([
      "Larger tiles",
      "Smaller tiles",
      "Keep the pane's zoom",
    ]),
  );
  run("view.larger-tiles");
  run("view.smaller-tiles");
  run("view.keep-zoom");
  expect(calls).toEqual(["zoom 110", "zoom 100", "keep true"]);
});
