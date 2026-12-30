import { expect, test } from "bun:test";
import { rowOffsets, scrollToShow, visibleRows } from "./virtual-rows";

// Rows of 20, 20, 100 and 20 px: they start at 0, 20, 40 and 140; 160 in all.
const offsets = rowOffsets([20, 20, 100, 20]);

test("each row starts where the ones above it end", () => {
  expect(offsets).toEqual([0, 20, 40, 140, 160]);
  expect(rowOffsets([])).toEqual([0]);
});

test("only the rows in view are drawn, with a few more either side", () => {
  expect(visibleRows(offsets, 0, 30, 0)).toEqual({ first: 0, last: 2 });
  expect(visibleRows(offsets, 50, 10, 0)).toEqual({ first: 2, last: 3 });
  expect(visibleRows(offsets, 50, 10, 1)).toEqual({ first: 1, last: 4 });
  // Scrolled past the end (rows removed meanwhile): the last rows still draw.
  expect(visibleRows(offsets, 500, 30, 0)).toEqual({ first: 3, last: 4 });
  expect(visibleRows(rowOffsets([]), 0, 30, 5)).toEqual({ first: 0, last: 0 });
});

test("the cursor's row is scrolled into view, moving as little as needed", () => {
  // Below the view: its bottom at the view's bottom.
  expect(scrollToShow(offsets, 3, 0, 50)).toBe(110);
  // Above the view: its top at the view's top.
  expect(scrollToShow(offsets, 0, 100, 50)).toBe(0);
  // In view already: no move.
  expect(scrollToShow(offsets, 2, 30, 200)).toBe(30);
  // Taller than the view: its top shows.
  expect(scrollToShow(offsets, 2, 0, 50)).toBe(40);
});
