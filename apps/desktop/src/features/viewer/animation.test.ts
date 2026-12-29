import { expect, test } from "bun:test";
import {
  cycleSpeed,
  frameDelayMs,
  SPEEDS,
  speedLabel,
  stepFrame,
  stepSpeed,
} from "./animation";

test("speed_cycles_through_five_steps", () => {
  expect(SPEEDS).toEqual([0.25, 0.5, 1, 2, 4]);
  const seen = [1];
  for (let i = 0; i < 5; i++) seen.push(cycleSpeed(seen[seen.length - 1] ?? 1));
  expect(seen).toEqual([1, 2, 4, 0.25, 0.5, 1]);
  // [ and ] stop at the ends rather than wrapping.
  expect(stepSpeed(4, "faster")).toBe(4);
  expect(stepSpeed(0.25, "slower")).toBe(0.25);
  expect(stepSpeed(1, "slower")).toBe(0.5);
  expect(speedLabel(0.25)).toBe("0.25x");
  expect(speedLabel(2)).toBe("2x");
});

test("frame_step_wraps_at_the_ends", () => {
  expect(stepFrame(0, 10, "back")).toBe(9);
  expect(stepFrame(9, 10, "forward")).toBe(0);
  expect(stepFrame(4, 10, "forward")).toBe(5);
  expect(stepFrame(0, 1, "forward")).toBe(0);
  expect(stepFrame(0, 0, "back")).toBe(0);
});

test("a frame waits its own time at the speed chosen, as browsers time GIFs", () => {
  // 100 ms frames: 50 ms at twice the speed.
  expect(frameDelayMs(100_000, 2)).toBe(50);
  // A GIF's 0 or 10 ms means "as fast as allowed", which browsers draw at 100 ms.
  expect(frameDelayMs(0, 1)).toBe(100);
  expect(frameDelayMs(10_000, 1)).toBe(100);
  expect(frameDelayMs(40_000, 0.25)).toBe(160);
});
