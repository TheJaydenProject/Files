import { beforeEach, expect, test } from "bun:test";
import { buildKeymap } from "./keymap";
import { menuEntries } from "./menus";
import { type AllControls, registerAllCommands } from "./register-all";
import { getCommand, listCommands, resetRegistryForTests } from "./registry";
import type { WindowTabControls } from "./window-tab-commands";

const CTX = { area: "main" as const };
const calls: string[] = [];
let count = 2;
const windowTabs: WindowTabControls = {
  newTab: () => calls.push("new"),
  close: (index) => calls.push(`close ${index ?? "shown"}`),
  closeOthers: (index) => calls.push(`closeOthers ${index ?? "shown"}`),
  next: () => calls.push("next"),
  previous: () => calls.push("previous"),
  move: (by, index) => calls.push(`move ${by} ${index ?? "shown"}`),
  toNewWindow: (index) => calls.push(`toNewWindow ${index ?? "shown"}`),
  count: () => count,
};
/** Controls that do nothing: these tests only need the other commands to exist. */
const inert = new Proxy({}, { get: () => () => null });

beforeEach(() => {
  resetRegistryForTests();
  calls.length = 0;
  count = 2;
  registerAllCommands({
    app: inert,
    pane: inert,
    select: inert,
    frame: inert,
    paneView: inert,
    viewPane: inert,
    columns: inert,
    group: inert,
    view: inert,
    places: inert,
    windowTabs,
    ops: inert,
    notes: inert,
    checksums: inert,
    preview: inert,
    viewer: inert,
    marks: inert,
    sizes: inert,
    git: inert,
    search: inert,
    archive: inert,
    rename: inert,
    bin: inert,
    compare: inert,
    capture: inert,
    editor: inert,
    jsonTree: inert,
    bytes: inert,
    terminal: inert,
  } as AllControls);
});

test("window-tab keys parse and claim keys no other command in the window has", () => {
  const km = buildKeymap(listCommands(), {});
  expect(km.invalid).toEqual([]);
  expect(km.conflicts).toEqual([]);
  const expected: Record<string, string> = {
    "Ctrl+Alt+T": "window-tabs.new",
    "Ctrl+Alt+W": "window-tabs.close",
    "Ctrl+Alt+PageDown": "window-tabs.next",
    "Ctrl+Alt+PageUp": "window-tabs.previous",
  };
  for (const [keys, id] of Object.entries(expected)) {
    expect([keys, km.lookup("main", keys)]).toEqual([keys, id]);
  }
});

test("the window tab menu lists its items, greyed where one window tab is left", () => {
  const titles = () =>
    menuEntries(listCommands(), "windowTab", CTX, () => []).map((e) =>
      e.kind === "item" ? `${e.title}${e.isEnabled ? "" : " (off)"}` : "|",
    );
  expect(titles()).toEqual([
    "New window tab",
    "|",
    "Close the window tab",
    "Close the other window tabs",
    "|",
    "Move the window tab left",
    "Move the window tab right",
    "Open the window tab in a new window",
  ]);
  count = 1;
  expect(titles()).toEqual([
    "New window tab",
    "|",
    "Close the window tab (off)",
    "Close the other window tabs (off)",
    "|",
    "Move the window tab left",
    "Move the window tab right",
    "Open the window tab in a new window (off)",
  ]);
});

test("from a window tab's menu a command acts on that tab; from a key, on the shown one", async () => {
  const run = async (id: string, args?: unknown) =>
    getCommand(id)?.run(CTX, args);
  await run("window-tabs.close", { index: 2 });
  await run("window-tabs.close");
  await run("window-tabs.close", { index: "x" });
  await run("window-tabs.close-others", { index: 1 });
  await run("window-tabs.move-left", { index: 3 });
  await run("window-tabs.move-right");
  await run("window-tabs.to-new-window", { index: 0 });
  await run("window-tabs.new");
  await run("window-tabs.next");
  await run("window-tabs.previous");
  expect(calls).toEqual([
    "close 2",
    "close shown",
    "close shown",
    "closeOthers 1",
    "move -1 3",
    "move 1 shown",
    "toNewWindow 0",
    "new",
    "next",
    "previous",
  ]);
});

test("the main menu offers a new window tab after New window, by the command palette", () => {
  const items = menuEntries(listCommands(), "main", CTX, () => []).flatMap(
    (e) => (e.kind === "item" ? [e.title] : ["|"]),
  );
  const palette = items.indexOf("Command palette");
  expect(palette).toBeGreaterThanOrEqual(0);
  expect(items.slice(palette + 1, palette + 3)).toEqual([
    "New window",
    "New window tab",
  ]);
});
