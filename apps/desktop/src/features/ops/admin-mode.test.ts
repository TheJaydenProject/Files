import { expect, test } from "bun:test";
import { adminPillText } from "./admin-mode";

test("the Admin pill counts down the minutes and seconds left, never below zero", () => {
  const until = 1_000_000_000;
  expect(adminPillText(until, until - 299_500)).toBe("Admin 5:00");
  expect(adminPillText(until, until - 61_000)).toBe("Admin 1:01");
  expect(adminPillText(until, until - 59_000)).toBe("Admin 0:59");
  expect(adminPillText(until, until + 5_000)).toBe("Admin 0:00");
});
