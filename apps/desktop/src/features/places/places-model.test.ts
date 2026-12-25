import { expect, test } from "bun:test";
import {
  filterRecents,
  matchFolderName,
  paletteMode,
  rankRecents,
} from "./places-model";

const DAY = 86_400_000;
const now = 100 * DAY;

test("recents rank by decayed visits", () => {
  // 10 visits 28 days ago score 2.5; 3 visits today score 3.
  const ranked = rankRecents(
    [
      { folder: "C:\\old", visits: 10, lastMs: now - 28 * DAY },
      { folder: "C:\\new", visits: 3, lastMs: now },
    ],
    now,
  );
  expect(ranked.map((r) => r.folder)).toEqual(["C:\\new", "C:\\old"]);
});

test("the recent list filters by any part of the folder, ignoring case", () => {
  const all = [
    { folder: "C:\\src\\app", visits: 1, lastMs: now },
    { folder: "D:\\Photos", visits: 1, lastMs: now },
  ];
  expect(filterRecents(all, "PHO").map((r) => r.folder)).toEqual([
    "D:\\Photos",
  ]);
  expect(filterRecents(all, "").length).toBe(2);
});

test("go to matches a bare name in the pane", () => {
  expect(matchFolderName("proj", ["Downloads", "Projects"])).toBe("Projects");
  // A name that starts with it wins over one that only contains it.
  expect(matchFolderName("ap", ["Maps", "Apps"])).toBe("Apps");
  expect(matchFolderName("MAP", ["Maps", "Apps"])).toBe("Maps");
  expect(matchFolderName("zzz", ["Maps"])).toBeUndefined();
  expect(matchFolderName("", ["Maps"])).toBeUndefined();
});

test("palette path mode", () => {
  expect(paletteMode("C:\\x")).toBe("path");
  expect(paletteMode("d:")).toBe("path");
  expect(paletteMode("\\\\srv\\share")).toBe("path");
  expect(paletteMode("~")).toBe("path");
  expect(paletteMode("src\\app")).toBe("path");
  expect(paletteMode("swap")).toBe("command");
  expect(paletteMode("Close the tab")).toBe("command");
});
