import { expect, test } from "bun:test";
import { Turns } from "./turns";

test("of answers that cross on the way back, only each tab's latest ask counts", () => {
  const turns = new Turns();
  const first = turns.begin(1);
  const other = turns.begin(2);
  const second = turns.begin(1);
  expect(turns.isLatest(1, first)).toBe(false);
  expect(turns.isLatest(1, second)).toBe(true);
  expect(turns.isLatest(2, other)).toBe(true);
});
