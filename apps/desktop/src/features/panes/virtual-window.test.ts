import { expect, test } from "bun:test";
import { computeWindow, rowsToRender } from "./virtual-window";

test("the cursor's row is always rendered, so the grid never names a missing row", () => {
  // Review B-13: after End, Ctrl+End or PageDown past the overscan,
  // aria-activedescendant named a row that only appeared after the scroll.
  expect(rowsToRender(10, 3, 11, 1000)).toEqual([10, 11, 12]);
  expect(rowsToRender(0, 3, 999, 1000)).toEqual([0, 1, 2, 999]);
  expect(rowsToRender(0, 0, 0, 0)).toEqual([]);
});

test("window maths", () => {
  expect(computeWindow(0, 240, 24, 1000, 5)).toEqual({ first: 0, count: 15 });
  expect(computeWindow(2400, 240, 24, 1000, 5)).toEqual({
    first: 95,
    count: 20,
  });
  expect(computeWindow(23900, 240, 24, 1000, 5)).toEqual({
    first: 990,
    count: 10,
  });
  expect(computeWindow(0, 240, 24, 0, 5)).toEqual({ first: 0, count: 0 });
});
