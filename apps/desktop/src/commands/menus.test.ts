import { expect, test } from "bun:test";
import { menuEntries } from "./menus";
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
  });
});
