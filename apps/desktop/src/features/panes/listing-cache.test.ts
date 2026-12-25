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
  };
}

test("ignores windows from older versions", () => {
  const c = new ListingCache();
  expect(c.accept({ version: 2, firstRow: 0, rows: [row("new")] })).toBe(true);
  expect(c.accept({ version: 1, firstRow: 0, rows: [row("old")] })).toBe(false);
  expect(c.row(0)?.name).toBe("new");
});

test("every change gives a new view, so React renders the rows again", () => {
  const c = new ListingCache();
  const before = c.view();
  c.accept({ version: 1, firstRow: 0, rows: [row("a")] });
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
  c.accept({ version: 1, firstRow: 0, rows: [row("a"), row("b")] });
  c.reset(2);
  expect(c.version).toBe(2);
  expect(c.row(0)).toBeUndefined();
  c.accept({ version: 2, firstRow: 1, rows: [row("c")] });
  expect(c.row(1)?.name).toBe("c");
});
