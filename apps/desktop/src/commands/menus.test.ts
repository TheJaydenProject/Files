import { expect, test } from "bun:test";
import { isReachable, menuEntries, runsWhenChosen } from "./menus";
import type { Command } from "./registry";

const CTX = { area: "main" as const };

function cmd(
  id: string,
  group: string,
  order: number,
  extra: Partial<Command> = {},
): Command {
  return {
    id,
    on: "tab",
    areas: ["main"],
    title: id,
    menus: [{ area: "tab", group, order }],
    run: () => {},
    ...extra,
  };
}

test("items follow their order, with a separator between groups", () => {
  const entries = menuEntries(
    [cmd("c", "tab", 30), cmd("a", "close", 10), cmd("b", "close", 20)],
    "tab",
    CTX,
    () => [],
  );
  expect(entries.map((e) => (e.kind === "item" ? e.id : "|"))).toEqual([
    "a",
    "b",
    "|",
    "c",
  ]);
});

test("only commands in that menu, and hidden ones left out", () => {
  const entries = menuEntries(
    [
      cmd("shown", "g", 1),
      cmd("hidden", "g", 2, { when: () => false }),
      {
        ...cmd("elsewhere", "g", 3),
        menus: [{ area: "crumb", group: "g", order: 3 }],
      },
    ],
    "tab",
    CTX,
    () => [],
  );
  expect(entries.map((e) => (e.kind === "item" ? e.id : "|"))).toEqual([
    "shown",
  ]);
});

test("items carry their keys, their menu text and whether they work", () => {
  const [entry] = menuEntries(
    [
      cmd("x", "g", 1, {
        title: "Close the tab",
        menuText: () => "Close Downloads",
        enabled: () => false,
      }),
    ],
    "tab",
    CTX,
    (id) => (id === "x" ? ["Ctrl+W", "Ctrl+F4"] : []),
  );
  expect(entry).toEqual({
    kind: "item",
    id: "x",
    title: "Close Downloads",
    keys: ["Ctrl+W", "Ctrl+F4"],
    isEnabled: false,
    // It says no reason: none is shown.
    why: null,
    isOn: null,
    submenu: null,
  });
});

test("a toggle's item says whether it is on; others have no state", () => {
  const entries = menuEntries(
    [
      cmd("on", "g", 1, { lit: () => true }),
      cmd("off", "g", 2, { lit: () => false }),
      cmd("text", "g", 3, { lit: () => "3 running" }),
    ],
    "tab",
    CTX,
    () => [],
  );
  expect(entries.map((e) => (e.kind === "item" ? e.isOn : "|"))).toEqual([
    true,
    false,
    null,
  ]);
});

test("an item that opens a submenu names the menu it opens", () => {
  const entries = menuEntries(
    [cmd("view", "g", 1, { submenu: "view" }), cmd("plain", "g", 2)],
    "tab",
    CTX,
    () => [],
  );
  expect(entries.map((e) => (e.kind === "item" ? e.submenu : "|"))).toEqual([
    "view",
    null,
  ]);
});

test("a greyed item that says why is reached by the arrow keys, and doesn't run", () => {
  const entries = menuEntries(
    [
      cmd("works", "g", 1),
      cmd("server", "g", 2, {
        enabled: () => false,
        why: () => "Needs the books' server, not set up yet.",
      }),
      cmd("greyed", "g", 3, { enabled: () => false }),
    ],
    "tab",
    CTX,
    () => [],
  );
  const items = entries.flatMap((e) => (e.kind === "item" ? [e] : []));
  // Keyboard and screen-reader users land on the greyed item and hear its reason.
  expect(items.map(isReachable)).toEqual([true, true, false]);
  expect(items.map(runsWhenChosen)).toEqual([true, false, false]);
});
