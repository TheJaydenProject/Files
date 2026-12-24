import { expect, test } from "bun:test";
import { statusText } from "./status-line";

test("counts with digit grouping and the total size", () => {
  expect(statusText({ folders: 3, files: 23, bytes: 209920 })).toBe(
    "3 folders  23 files  205 KB",
  );
  expect(statusText({ folders: 100, files: 100_000, bytes: 0 })).toBe(
    "100 folders  100,000 files  0 bytes",
  );
});

test("one of each is singular", () => {
  expect(statusText({ folders: 1, files: 1, bytes: 1 })).toBe(
    "1 folder  1 file  1 byte",
  );
});
