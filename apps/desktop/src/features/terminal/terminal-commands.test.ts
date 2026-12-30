import { beforeEach, expect, test } from "bun:test";
import { buildKeymap } from "../../commands/keymap";
import {
  getCommand,
  listCommands,
  resetRegistryForTests,
  titleOf,
} from "../../commands/registry";
import {
  registerTerminalCommands,
  type TerminalControls,
} from "./terminal-commands";

let calls: string[] = [];
beforeEach(() => {
  resetRegistryForTests();
  calls = [];
  const controls = new Proxy({} as TerminalControls, {
    get:
      (_target, name) =>
      (...args: unknown[]) => {
        calls.push([String(name), ...args.map(String)].join(" "));
        return false;
      },
  });
  registerTerminalCommands(controls);
});

const menuTitles = (area: "main" | "pane") =>
  listCommands()
    .filter((c) => c.menus?.some((m) => m.area === area))
    .map((c) => titleOf(c, { area: "main" }));

test("Ctrl+J shows or hides the terminal, even while typing in it", () => {
  const map = buildKeymap(listCommands(), {});
  expect(map.lookup("main", "Ctrl+J")).toBe("terminal.toggle");
  expect(map.inFields("terminal.toggle")).toBe(true);
  void getCommand("terminal.toggle")?.run({ area: "main" });
  expect(calls).toEqual(["toggle"]);
});

test("the menus have Part II's terminal items", () => {
  expect(menuTitles("main")).toEqual([
    "Show or hide the terminal",
    "Open terminal here",
  ]);
  expect(menuTitles("pane")).toEqual([
    "Open terminal here",
    "Open terminal in folder under cursor",
  ]);
});

test("the palette has Focus terminal or list and the two follow switches", () => {
  const titles = listCommands().map((c) => titleOf(c, { area: "main" }));
  for (const title of [
    "Focus terminal or list",
    "Terminal follows pane",
    "Pane follows terminal",
  ]) {
    expect(titles).toContain(title);
  }
  expect(getCommand("terminal.follows-pane")?.lit).toBeDefined();
  expect(getCommand("terminal.pane-follows")?.lit).toBeDefined();
  void getCommand("terminal.open-under-cursor")?.run({ area: "main" });
  void getCommand("terminal.focus")?.run({ area: "main" });
  expect(calls).toEqual(["openUnderCursor", "focusToggle"]);
});
