import { beforeEach, expect, test } from "bun:test";
import type { SortSpec } from "../bindings";
import { buildKeymap } from "./keymap";
import { menuEntries } from "./menus";
import { type PaneViewControls, registerPaneCommands } from "./pane-commands";
import { getCommand, listCommands, resetRegistryForTests } from "./registry";

const CTX = { area: "main" as const };
let sort: SortSpec | null = null;
let zoom: number | null = 100;
const calls: string[] = [];
const pane: PaneViewControls = {
  sort: () => sort,
  setSort: (next) => {
    sort = next;
    calls.push(`${next.field} ${next.descending ? "desc" : "asc"}`);
  },
  zoom: () => zoom,
  setZoom: (next) => {
    zoom = next;
    calls.push(`zoom ${next}`);
  },
};

beforeEach(() => {
  resetRegistryForTests();
  sort = { field: "name", descending: false, foldersFirst: true };
  zoom = 100;
  calls.length = 0;
  registerPaneCommands(pane, {
    toggleHidden: () => calls.push("hidden"),
    zoomWindow: (by) => calls.push(`window ${by}`),
  });
});

test("the zoom keys claim their keys and step the pane and the window", async () => {
  const km = buildKeymap(listCommands(), {});
  expect([km.invalid, km.conflicts]).toEqual([[], []]);
  const ids = [
    "Ctrl+=",
    "Ctrl+-",
    "Ctrl+0",
    "Ctrl+Shift+=",
    "Ctrl+Shift+-",
    "Ctrl+Shift+0",
  ].map((keys) => km.lookup("main", keys));
  expect(ids).toEqual([
    "view.zoom-in",
    "view.zoom-out",
    "view.zoom-reset",
    "window.zoom-in",
    "window.zoom-out",
    "window.zoom-reset",
  ]);
  for (const id of ids) await run(id ?? "");
  expect(calls).toEqual([
    "zoom 110",
    "zoom 100",
    "zoom 100",
    "window 1",
    "window -1",
    "window 0",
  ]);
});

const run = (id: string) => getCommand(id)?.run(CTX);

test("Ctrl+H and Ctrl+Shift+F claim their keys", () => {
  const km = buildKeymap(listCommands(), {});
  expect([km.invalid, km.conflicts]).toEqual([[], []]);
  expect(km.lookup("main", "Ctrl+H")).toBe("view.toggle-hidden");
  expect(km.lookup("main", "Ctrl+Shift+F")).toBe("sort.folders-first");
});

test("a column keeps the direction, and a direction keeps the column", async () => {
  await run("sort.descending");
  await run("sort.by-size");
  await run("sort.ascending");
  await run("sort.by-modified");
  expect(calls).toEqual(["name desc", "size desc", "size asc", "modified asc"]);
});

test("Folders first toggles, and is lit while on", async () => {
  const foldersFirst = getCommand("sort.folders-first");
  expect(foldersFirst?.lit?.(CTX)).toBe(true);
  await run("sort.folders-first");
  expect(sort?.foldersFirst).toBe(false);
  expect(foldersFirst?.lit?.(CTX)).toBe(false);
});

test("the current column and direction are lit", () => {
  expect(getCommand("sort.by-name")?.lit?.(CTX)).toBe(true);
  expect(getCommand("sort.by-size")?.lit?.(CTX)).toBe(false);
  expect(getCommand("sort.ascending")?.lit?.(CTX)).toBe(true);
  expect(getCommand("sort.descending")?.lit?.(CTX)).toBe(false);
});

test("the sort menu lists the columns, the directions, then Folders first", () => {
  const titles = listCommands()
    .flatMap((c) =>
      (c.menus ?? [])
        .filter((m) => m.area === "sort")
        .map((m) => ({ order: m.order, title: c.title })),
    )
    .sort((a, b) => a.order - b.order)
    .map((m) => m.title);
  expect(titles).toEqual([
    "Sort by name",
    "Sort by size",
    "Sort by modified",
    "Sort by created",
    "Sort by accessed",
    "Sort by extension",
    "Sort ascending",
    "Sort descending",
    "Folders first",
  ]);
});

test("Ctrl+H shows or hides hidden and system files", async () => {
  await run("view.toggle-hidden");
  expect(calls).toEqual(["hidden"]);
});

test("with no pane the sort commands do nothing", async () => {
  sort = null;
  await run("sort.by-size");
  await run("sort.folders-first");
  expect(calls).toEqual([]);
  expect(getCommand("sort.folders-first")?.lit?.(CTX)).toBe(false);
});

test("the main menu zooms the whole window in and out", () => {
  const items = menuEntries(listCommands(), "main", CTX, () => []);
  expect(items.map((e) => (e.kind === "item" ? e.title : "|"))).toEqual([
    "Zoom the whole window in",
    "Zoom the whole window out",
  ]);
});
