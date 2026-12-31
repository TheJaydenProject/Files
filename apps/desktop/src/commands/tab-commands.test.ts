import { beforeEach, expect, test } from "bun:test";
import { registerAppCommands } from "./app-commands";
import { type FrameControls, registerFrameCommands } from "./frame-commands";
import { buildKeymap } from "./keymap";
import { menuEntries } from "./menus";
import { registerNavCommands } from "./nav-commands";
import { listCommands, resetRegistryForTests } from "./registry";
import { registerTabCommands } from "./tab-commands";

const calls: string[] = [];
const frame: FrameControls = {
  switchPane: () => calls.push("switchPane"),
  moveSplit: () => calls.push("moveSplit"),
  resetSplit: () => calls.push("resetSplit"),
  tabs: (command, target) =>
    calls.push(`${command}${target ? ` ${target.pane}:${target.index}` : ""}`),
  jumpToTab: (n) => calls.push(`jump ${n}`),
  tabPlace: () => null,
  otherPlace: () => null,
  canReopenTab: () => false,
  swapPanes: () => calls.push("swap"),
  showFolderIn: (pane) => calls.push(`show ${pane}`),
  toggleTree: () => calls.push("toggleTree"),
  moveArea: (by) => calls.push(`area ${by}`),
  openPlace: (place, fromTab, where) =>
    calls.push(`open ${place} from ${fromTab} in ${where}`),
  openTabAt: (folder, name) => calls.push(`tab ${folder} ${name}`),
  showFileInOtherPane: (folder, name) =>
    calls.push(`show ${name} in ${folder}`),
  panePlaces: () => ({ left: null, right: null }),
  currentLayout: () => null,
  restoreLayout: () => calls.push("restore"),
};
const pane = {
  moveCursor() {},
  open() {},
  back() {},
  forward() {},
  up() {},
  refresh() {},
  editPath() {},
  openElsewhere() {},
};

beforeEach(() => {
  resetRegistryForTests();
  calls.length = 0;
  registerAppCommands({
    palette: () => {},
    settings: () => {},
    shortcuts: () => {},
    settingsFolder: () => {},
    keySheet: () => {},
    keysBack: () => {},
    newWindow: () => {},
    diagnostics: () => {},
    logFolder: () => {},
  });
  registerNavCommands(pane);
  registerFrameCommands(frame);
  registerTabCommands(frame);
});

test("every tab and pane key parses and claims its key alone", () => {
  const km = buildKeymap(listCommands(), {});
  expect(km.invalid).toEqual([]);
  expect(km.conflicts).toEqual([]);
  const expected: Record<string, string> = {
    "Ctrl+T": "tabs.new",
    "Ctrl+W": "tabs.close",
    "Ctrl+F4": "tabs.close",
    "Ctrl+Shift+D": "tabs.close-others",
    "Ctrl+Shift+W": "tabs.close-right",
    "Ctrl+Shift+T": "tabs.reopen-closed",
    "Ctrl+Tab": "tabs.next",
    "Ctrl+Shift+Tab": "tabs.previous",
    "Ctrl+1": "tabs.jump-1",
    "Ctrl+9": "tabs.jump-9",
    "Ctrl+Shift+PageUp": "tabs.move-left",
    "Ctrl+Shift+PageDown": "tabs.move-right",
    "Ctrl+U": "frame.swap-panes",
    "Ctrl+Shift+Left": "frame.show-in-left",
    "Ctrl+Shift+Right": "frame.show-in-right",
    F9: "frame.toggle-tree",
    F6: "frame.next-area",
    "Shift+F6": "frame.previous-area",
  };
  for (const [keys, id] of Object.entries(expected)) {
    expect([keys, km.lookup("main", keys)]).toEqual([keys, id]);
  }
});

test("F6 and Shift+F6 move to the next and previous area", async () => {
  const run = (id: string) =>
    listCommands()
      .find((c) => c.id === id)
      ?.run({ area: "main" });
  await run("frame.next-area");
  await run("frame.previous-area");
  await run("frame.toggle-tree");
  expect(calls).toEqual(["area 1", "area -1", "toggleTree"]);
});

test("a tab menu's tab reaches the command; a key acts on the shown tab", async () => {
  const close = listCommands().find((c) => c.id === "tabs.close");
  await close?.run({ area: "main" }, { pane: 1, index: 2 });
  await close?.run({ area: "main" });
  await close?.run({ area: "main" }, { pane: "x" });
  expect(calls).toEqual(["close 1:2", "close", "close"]);
});

test("the crumb menu opens the crumb's folder in a new tab or the other pane", async () => {
  const crumbMenu = listCommands().filter((c) =>
    c.menus?.some((m) => m.area === "crumb"),
  );
  expect(crumbMenu.map((c) => c.title)).toEqual([
    "Open in new tab",
    "Open in other pane",
  ]);
  expect(crumbMenu.every((c) => c.palette === false)).toBe(true);
  const crumb = { tab: 4, place: "C:\\Users" };
  for (const c of crumbMenu) await c.run({ area: "main" }, crumb);
  await crumbMenu[0]?.run({ area: "main" }, { tab: "x" });
  expect(calls).toEqual([
    "open C:\\Users from 4 in newTab",
    "open C:\\Users from 4 in otherPane",
  ]);
});

test("the tab menu lists Part II's items in order, then the drag twins", () => {
  const titles = listCommands()
    .flatMap((c) =>
      (c.menus ?? [])
        .filter((m) => m.area === "tab")
        .map((m) => ({ order: m.order, title: c.title })),
    )
    .sort((a, b) => a.order - b.order)
    .map((m) => m.title);
  expect(titles).toEqual([
    "Close the tab",
    "Close the other tabs",
    "Close the tabs to the right",
    "Close all the tabs",
    "Duplicate the tab",
    "Reopen the closed tab",
    "Move the tab to the other pane",
    "Move the tab left",
    "Move the tab right",
    "Open the tab in a new window",
  ]);
});

test("the pane menu also closes the other tabs and moves the tab to the other pane", () => {
  const items = menuEntries(listCommands(), "pane", { area: "main" }, () => []);
  const titles = items.flatMap((e) => (e.kind === "item" ? [e.title] : []));
  expect(titles).toContain("Close the other tabs");
  expect(titles).toContain("Move the tab to the other pane");
});
