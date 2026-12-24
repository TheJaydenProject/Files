import { expect, test } from "bun:test";
import { computeWindow } from "./virtual-window";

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
