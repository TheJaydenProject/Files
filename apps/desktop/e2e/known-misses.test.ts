import { expect, test } from "bun:test";
import { KNOWN_MISSES, knownMiss } from "./known-misses";

test("a quiet run at v1's numbers passes, and a new regression still fails", () => {
  // Review B-6: cold start was held to DESIGN's 400 ms though v1 measured up to 837 ms,
  // so the reference PC could never pass and a regression hid in a failing step.
  const cold = KNOWN_MISSES.coldStartMs;
  expect(knownMiss(837, cold).isWithin).toBe(true);
  expect(knownMiss(930, cold).isWithin).toBe(false);
  expect(knownMiss(837, cold).text).toBe(
    "837 ms (≤ 921: v1's 837 ms plus 10 %; DESIGN's target is 400 ms, a known miss)",
  );
  expect(knownMiss(171, KNOWN_MISSES.launchWindowMedianMs).isWithin).toBe(true);
  expect(knownMiss(190, KNOWN_MISSES.launchWindowMedianMs).isWithin).toBe(
    false,
  );
  expect(knownMiss(279, KNOWN_MISSES.webviewMb).isWithin).toBe(true);
  expect(knownMiss(281, KNOWN_MISSES.webviewMb).isWithin).toBe(false);
});
