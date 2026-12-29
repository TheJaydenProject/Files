import { beforeAll, expect, test } from "bun:test";
import { buildKeymap, type Keymap } from "./keymap";
import { formatSequence, KeyParseError, parseSequence } from "./keys";
import { type AllControls, registerAllCommands } from "./register-all";
import {
  type Area,
  type Ctx,
  getCommand,
  listCommands,
  type MenuArea,
  resetRegistryForTests,
  titleOf,
} from "./registry";

// Part II's keys, menu items and dialogs, each tagged with the slice that delivers it
// (roadmap rule 4). scripts/parity-from-design.py writes the file from DESIGN.md, which
// stays local; this test reads only the committed copy.

interface KeyRow {
  area: Area;
  keys: string;
  title: string;
  slice: number;
}
interface MenuRow {
  menu: MenuArea;
  item: string;
  /** The item's wording in Files, where it differs. */
  files?: string;
  slice: number;
}
interface DialogRow {
  dialog: string;
  /** The command that opens it. */
  command?: string;
  slice: number;
}
interface Parity {
  CURRENT_SLICE: number;
  /** Slices at or below CURRENT_SLICE that haven't landed yet (the roadmap lets 8, 9 and
   * 10 come in any order): their rows wait. */
  PENDING_SLICES?: number[];
  key: KeyRow[];
  menu: MenuRow[];
  dialog: DialogRow[];
}

const parity = Bun.TOML.parse(
  await Bun.file(
    new URL("../../../../tests/parity.toml", import.meta.url),
  ).text(),
) as Parity;
/** The rows due by `current`, less those of a slice still pending. */
function dueRows<T extends { slice: number }>(
  rows: readonly T[],
  current: number,
  pending: readonly number[],
): T[] {
  return rows.filter((r) => r.slice <= current && !pending.includes(r.slice));
}
const due = <T extends { slice: number }>(rows: readonly T[]) =>
  dueRows(rows, parity.CURRENT_SLICE, parity.PENDING_SLICES ?? []);

/**
 * Controls that do nothing: building the registry only needs them to exist. Any member,
 * read or called, is as inert, so a menu's wording can ask them (Paste asks the clipboard).
 */
const inert: unknown = new Proxy(() => null, {
  get: () => inert,
  apply: () => null,
});
const CTX: Ctx = { area: "main" };
let keymap: Keymap;

beforeAll(() => {
  // Test files share one process, and others leave their commands registered.
  resetRegistryForTests();
  registerAllCommands(inert as AllControls);
  keymap = buildKeymap(listCommands(), {});
});

const spelled = (keys: string) => formatSequence(parseSequence(keys));
/** Menu wording compared loosely: case, a trailing "..." and spacing don't count. */
const loose = (s: string) =>
  s
    .toLowerCase()
    .replace(/\.\.\.|…/g, "")
    .replace(/\s+/g, " ")
    .trim();

test("rows of a pending slice wait, so slices 8, 9 and 10 can land in any order", () => {
  const rows = [{ slice: 6 }, { slice: 7 }, { slice: 8 }, { slice: 9 }];
  expect(dueRows(rows, 8, [7])).toEqual([{ slice: 6 }, { slice: 8 }]);
  expect(dueRows(rows, 6, [])).toEqual([{ slice: 6 }]);
  // Only slices not yet landed wait: never the current one.
  expect(parity.PENDING_SLICES ?? []).not.toContain(parity.CURRENT_SLICE);
});

test("the parity file has rows from each part of Part II", () => {
  expect(parity.CURRENT_SLICE).toBeGreaterThanOrEqual(2);
  for (const area of ["main", "viewer", "pdf", "book", "editor"]) {
    expect(parity.key.some((r) => r.area === area)).toBe(true);
  }
  for (const menu of ["main", "pane", "row", "tab", "crumb", "sort"]) {
    expect(parity.menu.some((r) => r.menu === menu)).toBe(true);
  }
  expect(parity.dialog.length).toBeGreaterThanOrEqual(26);
});

test("every key in the parity file follows the key grammar", () => {
  const unreadable = parity.key.flatMap((r) => {
    try {
      spelled(r.keys);
      return [];
    } catch (e) {
      if (!(e instanceof KeyParseError)) throw e;
      return [`${r.area} "${r.keys}": ${e.message}`];
    }
  });
  expect(unreadable).toEqual([]);
});

test("every key due by the current slice runs a command in its area", () => {
  const unbound = due(parity.key)
    .filter((r) => keymap.lookup(r.area, spelled(r.keys)) === undefined)
    .map((r) => `${r.area} ${r.keys} (${r.title}), slice ${r.slice}`);
  expect(unbound).toEqual([]);
});

test("every menu item due by the current slice is in its menu", () => {
  const titles = (menu: MenuArea) =>
    listCommands()
      .filter((c) => c.menus?.some((m) => m.area === menu))
      .flatMap((c) => [titleOf(c, CTX), c.menuText?.(CTX) ?? ""])
      .filter((t) => t !== "")
      .map(loose);
  const missing = due(parity.menu)
    .filter((r) => {
      const wanted = loose(r.files ?? r.item);
      // "Sort by <column>" stands for one item per column.
      const pattern = new RegExp(
        `^${wanted.replace(/[.*+?^${}()|[\]\\]/g, "\\$&").replace(/<[^>]+>/g, ".+")}$`,
      );
      return !titles(r.menu).some((t) => pattern.test(t));
    })
    .map((r) => `${r.menu}: ${r.files ?? r.item}, slice ${r.slice}`);
  expect(missing).toEqual([]);
});

test("every dialog due by the current slice is opened by a command", () => {
  const unopened = due(parity.dialog)
    .filter(
      (r) => r.command === undefined || getCommand(r.command) === undefined,
    )
    .map((r) => `${r.dialog} (${r.command ?? "no command"}), slice ${r.slice}`);
  expect(unopened).toEqual([]);
});
