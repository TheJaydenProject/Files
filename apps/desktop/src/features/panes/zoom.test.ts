import { expect, test } from "bun:test";
import { scaleStep, zoomStep } from "./zoom";

test("pane zoom steps by 10 between 50 and 300, and 0 goes back to 100", () => {
  expect(zoomStep(300, 1)).toBe(300);
  expect(zoomStep(110, -1)).toBe(100);
  expect(zoomStep(50, -1)).toBe(50);
  expect(zoomStep(170, 0)).toBe(100);
  // A value off the steps (a hand edit) moves to the next step.
  expect(zoomStep(105, 1)).toBe(110);
  expect(zoomStep(105, -1)).toBe(100);
});

test("window zoom steps by 0.1 between 0.5 and 3.0, rounded to one decimal", () => {
  expect(scaleStep(1.0, 1)).toBe(1.1);
  expect(scaleStep(1.1, 1)).toBe(1.2);
  expect(scaleStep(0.5, -1)).toBe(0.5);
  expect(scaleStep(3.0, 1)).toBe(3.0);
  expect(scaleStep(1.7, 0)).toBe(1.0);
});
