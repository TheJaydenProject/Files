import { expect, test } from "bun:test";
import {
  driveBarText,
  pcStatusText,
  statusText,
  zoomLabel,
} from "./status-line";

test("This PC counts its drives", () => {
  expect(pcStatusText(3)).toBe("3 drives");
  expect(pcStatusText(1)).toBe("1 drive");
});

test("the drive bar names the drive and its free space", () => {
  const gb = 1024 ** 3;
  expect(driveBarText({ letter: "C", free: 146 * gb })).toBe("C: 146 GB");
});

const NONE = { folders: 0, files: 0, bytes: 0 };

test("the selected counts come before the totals (DESIGN Part II)", () => {
  expect(
    statusText(
      { folders: 3, files: 23, bytes: 209920 },
      { folders: 0, files: 1, bytes: 4055 },
    ),
  ).toBe("0 / 3 folders  1 / 23 files  3.96 KB / 205 KB");
});

test("counts with digit grouping and the total size", () => {
  expect(statusText({ folders: 3, files: 23, bytes: 209920 }, NONE)).toBe(
    "0 / 3 folders  0 / 23 files  0 bytes / 205 KB",
  );
  expect(
    statusText(
      { folders: 100, files: 100_000, bytes: 0 },
      { folders: 0, files: 1000, bytes: 0 },
    ),
  ).toBe("0 / 100 folders  1,000 / 100,000 files  0 bytes / 0 bytes");
});

test("one of each is singular", () => {
  const one = { folders: 1, files: 1, bytes: 1 };
  expect(statusText(one, one)).toBe(
    "1 / 1 folder  1 / 1 file  1 byte / 1 byte",
  );
});

test("the zoom widget shows the picture size in icon views, the percent elsewhere", () => {
  expect(zoomLabel(100, 128)).toBe("128");
  expect(zoomLabel(150, 192)).toBe("192");
  expect(zoomLabel(110, null)).toBe("110%");
});
