import { expect, test } from "bun:test";
import type { Row_Serialize } from "../../bindings";
import { ListingCache } from "./listing-cache";

function row(name: string): Row_Serialize {
  return {
    id: 0,
    name,
    isDir: false,
    size: 1,
    modifiedMs: 0,
    attributes: 0,
    typeName: "",
    drive: null,
    selected: false,
    values: [],
    group: null,
    git: null,
    folder: null,
    cloud: null,
  };
}

test("ignores windows from older versions", () => {
  const c = new ListingCache();
  expect(
    c.accept({ version: 2, firstRow: 0, followRow: null, rows: [row("new")] }),
  ).toBe(true);
  expect(
    c.accept({ version: 1, firstRow: 0, followRow: null, rows: [row("old")] }),
  ).toBe(false);
  expect(c.row(0)?.name).toBe("new");
});

test("every change gives a new view, so React renders the rows again", () => {
  const c = new ListingCache();
  const before = c.view();
  c.accept({ version: 1, firstRow: 0, followRow: null, rows: [row("a")] });
  const after = c.view();
  expect(after).not.toBe(before);
  expect(after.row(0)?.name).toBe("a");
  expect(c.reset(1)).toBe(false);
  expect(c.view()).toBe(after);
  expect(c.reset(2)).toBe(true);
  expect(c.view()).not.toBe(after);
});

test("a newer version clears the rows of the old one", () => {
  const c = new ListingCache();
  c.accept({
    version: 1,
    firstRow: 0,
    followRow: null,
    rows: [row("a"), row("b")],
  });
  c.reset(2);
  expect(c.version).toBe(2);
  expect(c.row(0)).toBeUndefined();
  c.accept({ version: 2, firstRow: 1, followRow: null, rows: [row("c")] });
  expect(c.row(1)?.name).toBe("c");
});

test("a change in the folder keeps the old rows on screen until the new ones arrive", () => {
  const c = new ListingCache();
  c.accept({
    version: 1,
    firstRow: 0,
    followRow: null,
    rows: [row("a"), row("b")],
  });
  expect(c.reset(2, true)).toBe(true);
  expect(c.row(0)?.name).toBe("a");
  expect(c.isFresh(0)).toBe(false);
  c.accept({
    version: 2,
    firstRow: 0,
    followRow: null,
    rows: [row("new"), row("a")],
  });
  expect([c.row(0)?.name, c.isFresh(0), c.row(1)?.name]).toEqual([
    "new",
    true,
    "a",
  ]);
});

test("another folder's listing never shows the old folder's rows", () => {
  const c = new ListingCache();
  c.accept({ version: 1, firstRow: 0, followRow: null, rows: [row("a")] });
  c.reset(2, true);
  c.reset(3, false);
  expect([c.row(0), c.isFresh(0)]).toEqual([undefined, false]);
});

test("stale rows stay on screen but are asked for again", () => {
  const c = new ListingCache();
  c.accept({ version: 3, firstRow: 0, followRow: null, rows: [row("a")] });
  const before = c.view();
  c.stale();
  expect(c.row(0)?.name).toBe("a");
  expect(c.isFresh(0)).toBe(false);
  expect(c.view()).not.toBe(before);
  // The same version's window, asked for again, makes it fresh.
  c.accept({ version: 3, firstRow: 0, followRow: null, rows: [row("a")] });
  expect(c.isFresh(0)).toBe(true);
});
