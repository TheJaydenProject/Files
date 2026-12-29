import { expect, test } from "bun:test";
import {
  cellPlace,
  cellsAcross,
  computeGridWindow,
  gridStep,
} from "./grid-window";

test("a cell's row is floor(index / columns), its column the remainder", () => {
  expect(cellPlace(9, { across: 4, flow: "rows" })).toEqual({ line: 2, at: 1 });
  expect(cellPlace(0, { across: 4, flow: "rows" })).toEqual({ line: 0, at: 0 });
  // In List the lines are columns: cell 7 of 3 a column is column 2, second down.
  expect(cellPlace(7, { across: 3, flow: "columns" })).toEqual({
    line: 2,
    at: 1,
  });
});

test("the window covers the rows on screen, whole, plus overscan rows", () => {
  // Four 100 x 120 cells a row; rows 2 to 4 show when scrolled to 240 in 300.
  expect(computeGridWindow(240, 300, { w: 100, h: 120 }, 4, 1000, 1)).toEqual({
    first: 4,
    count: 20,
  });
  // Near the end it stops at the last cell.
  expect(computeGridWindow(0, 1000, { w: 100, h: 120 }, 4, 10, 2)).toEqual({
    first: 0,
    count: 10,
  });
  expect(computeGridWindow(0, 300, { w: 100, h: 120 }, 4, 0, 2)).toEqual({
    first: 0,
    count: 0,
  });
});

test("as many cells fit across as whole cells fit, at least one", () => {
  expect(cellsAcross(410, 100)).toBe(4);
  expect(cellsAcross(50, 100)).toBe(1);
});

test("in rows of cells, Left and Right step one cell and Up and Down one row", () => {
  const rows = { across: 4, flow: "rows" as const };
  expect(gridStep(3, "right", rows, 10)).toBe(4);
  expect(gridStep(4, "left", rows, 10)).toBe(3);
  expect(gridStep(0, "left", rows, 10)).toBe(0);
  expect(gridStep(9, "right", rows, 10)).toBe(9);
  expect(gridStep(1, "down", rows, 10)).toBe(5);
  expect(gridStep(5, "up", rows, 10)).toBe(1);
  expect(gridStep(2, "up", rows, 10)).toBe(2);
  // The last row is shorter: Down from above its gap lands on its last cell.
  expect(gridStep(6, "down", rows, 10)).toBe(9);
  expect(gridStep(9, "down", rows, 10)).toBe(9);
});

test("in List, Up and Down step one cell and Left and Right one column", () => {
  const list = { across: 3, flow: "columns" as const };
  expect(gridStep(2, "down", list, 8)).toBe(3);
  expect(gridStep(3, "up", list, 8)).toBe(2);
  expect(gridStep(1, "right", list, 8)).toBe(4);
  expect(gridStep(4, "left", list, 8)).toBe(1);
  expect(gridStep(5, "right", list, 8)).toBe(7);
  expect(gridStep(6, "right", list, 8)).toBe(6);
});

test("in the details views Left and Right leave the cursor where it is", () => {
  const details = { across: 1, flow: "rows" as const };
  expect(gridStep(3, "left", details, 10)).toBe(3);
  expect(gridStep(3, "right", details, 10)).toBe(3);
  expect(gridStep(3, "down", details, 10)).toBe(4);
  expect(gridStep(0, "up", details, 10)).toBe(0);
});
