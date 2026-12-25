import { expect, test } from "bun:test";
import { formatDate } from "./format-date";

test("relative dates", () => {
  const now = Date.UTC(2026, 11, 23, 12, 0); // Wed 23 Dec 2026
  const at = (d: number, h: number, m: number) => Date.UTC(2026, 11, d, h, m);
  expect(formatDate(at(23, 9, 31), now, "relative", "UTC")).toBe("Today 09:31");
  expect(formatDate(at(22, 9, 31), now, "relative", "UTC")).toBe(
    "Yesterday 09:31",
  );
  expect(formatDate(at(21, 14, 5), now, "relative", "UTC")).toBe("Mon 14:05");
  expect(formatDate(at(14, 9, 31), now, "relative", "UTC")).toBe(
    "14 Dec 09:31",
  );
  expect(formatDate(Date.UTC(2025, 11, 14), now, "relative", "UTC")).toBe(
    "14 Dec 2025",
  );
  expect(formatDate(at(14, 9, 31), now, "date", "UTC")).toBe(
    "2026-12-14 09:31",
  );
});

test("days are counted in the given time zone", () => {
  // 23 Dec 20:00 UTC is already 24 Dec 05:00 in Tokyo (UTC+9).
  const now = Date.UTC(2026, 11, 24, 3, 0); // 24 Dec 12:00 in Tokyo
  expect(
    formatDate(Date.UTC(2026, 11, 23, 20, 0), now, "relative", "Asia/Tokyo"),
  ).toBe("Today 05:00");
});
