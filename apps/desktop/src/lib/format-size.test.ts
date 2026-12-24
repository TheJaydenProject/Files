import { expect, test } from "bun:test";
import { formatSize } from "./format-size";

test("sizes", () => {
  expect(
    [0, 1, 512, 4055, 209920, 1023999].map((b) => formatSize(b, 1024)),
  ).toEqual(["0 bytes", "1 byte", "512 bytes", "3.96 KB", "205 KB", "0.98 MB"]);
  expect(formatSize(4055, 1000)).toBe("4.06 kB");
  expect(formatSize(1_500_000_000, 1024)).toBe("1.40 GB");
});

test("rounding up to the next figure keeps three figures", () => {
  // 9.996 KB rounds to 10.0, not 10.00; 99.96 KB to 100, not 100.0.
  expect(formatSize(10236, 1024)).toBe("10.0 KB");
  expect(formatSize(102360, 1024)).toBe("100 KB");
});
