import { expect, test } from "bun:test";
import { driveBarText, pcStatusText, statusText } from "./status-line";

test("This PC counts its drives", () => {
  expect(pcStatusText(3)).toBe("3 drives");
  expect(pcStatusText(1)).toBe("1 drive");
});

test("the drive bar names the drive and its free space", () => {
  const gb = 1024 ** 3;
  expect(driveBarText({ letter: "C", free: 146 * gb })).toBe("C: 146 GB");
});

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
