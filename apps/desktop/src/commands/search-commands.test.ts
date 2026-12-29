import { beforeEach, expect, test } from "bun:test";
import { buildKeymap } from "./keymap";
import { formatSequence, parseSequence } from "./keys";
import { menuEntries } from "./menus";
import {
  getCommand,
  listCommands,
  type MenuArea,
  resetRegistryForTests,
} from "./registry";
import { registerSearchCommands, type SearchControls } from "./search-commands";

const CTX = { area: "main" as const };
let isResults = false;
let isSearching = false;
let matchCase = false;
let byFolder = false;
let canStart = false;
let isContents = false;
const calls: string[] = [];
const controls: SearchControls = {
  isResults: () => isResults,
  isContents: () => isContents,
  isSearching: () => isSearching,
  matchCase: () => matchCase,
  regex: () => false,
  byFolder: () => byFolder,
  canStartEverything: () => canStart,
  startEverything: () => calls.push("start everything"),
  open: (what) => calls.push(`open ${what}`),
  everywhere: () => calls.push("everywhere"),
  toggle: (option) => calls.push(`toggle ${option}`),
  toggleByFolder: () => calls.push("by folder"),
  stop: () => calls.push("stop"),
  goToFolder: () => calls.push("go to folder"),
  showInOtherPane: () => calls.push("other pane"),
};

beforeEach(() => {
  resetRegistryForTests();
  isResults = false;
  isSearching = false;
  matchCase = false;
  byFolder = false;
  canStart = false;
  isContents = false;
  calls.length = 0;
  registerSearchCommands(controls);
});

const items = (area: MenuArea) =>
  menuEntries(listCommands(), area, CTX, () => []).flatMap((e) =>
    e.kind === "item" ? [e.isOn ? `[x] ${e.title}` : e.title] : [],
  );

test("Ctrl+F searches names and Ctrl+E contents, from the main menu too", async () => {
  expect(items("main")).toEqual(["Search names", "Search contents"]);
  const keymap = buildKeymap(listCommands(), {});
  for (const keys of ["Ctrl+F", "Ctrl+E"]) {
    const id = keymap.lookup("main", formatSequence(parseSequence(keys)));
    await getCommand(id ?? "")?.run(CTX);
  }
  expect(calls).toEqual(["open names", "open contents"]);
});

test("contents results can't widen to the whole PC", () => {
  isResults = true;
  isContents = true;
  expect(items("pane")).not.toContain("Search everywhere");
  expect(items("pane")).toContain("Match case");
});

test("a results pane's menu has the search items; a folder's has none", () => {
  expect(items("pane")).toEqual([]);
  isResults = true;
  matchCase = true;
  expect(items("pane")).toEqual([
    "Search everywhere",
    "[x] Match case",
    "Regular expression",
    "Group the results by folder",
    "Go to the result's folder",
    "Show in other pane",
  ]);
  isSearching = true;
  expect(items("pane")).toContain("Stop the search");
  expect(items("pane")).not.toContain("Start Everything");
});

test("results read without a stopped Everything offer to start it", async () => {
  isResults = true;
  canStart = true;
  expect(items("pane")).toContain("Start Everything");
  await getCommand("search.start-everything")?.run(CTX);
  expect(calls).toEqual(["start everything"]);
});

test("in results, Ctrl+Shift+Enter goes to the result's folder and Alt+O shows it beside", async () => {
  isResults = true;
  const keymap = buildKeymap(listCommands(), {});
  for (const keys of ["Ctrl+Shift+Enter", "Alt+O"]) {
    const id = keymap.lookup("main", formatSequence(parseSequence(keys)));
    await getCommand(id ?? "")?.run(CTX);
  }
  await getCommand("search.match-case")?.run(CTX);
  await getCommand("search.by-folder")?.run(CTX);
  expect(calls).toEqual([
    "go to folder",
    "other pane",
    "toggle matchCase",
    "by folder",
  ]);
});
