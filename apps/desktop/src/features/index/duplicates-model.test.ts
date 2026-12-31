import { expect, test } from "bun:test";
import { foundText, setTitle, shownPath } from "./duplicates-model";

test("a set says how many files and each one's size", () => {
  expect(setTitle({ size: 1_500_000, paths: ["a", "b"] })).toBe(
    "2 files, 1.43 MB each",
  );
});

test("paths show from the folder searched", () => {
  expect(shownPath("C:\\pics\\sub\\two.jpg", "C:\\pics")).toBe("sub\\two.jpg");
  expect(shownPath("D:\\a.jpg", "D:\\")).toBe("a.jpg");
  expect(shownPath("C:\\other\\x", "C:\\pics")).toBe("C:\\other\\x");
  // A folder whose name only starts the same isn't the folder searched.
  expect(shownPath("C:\\picsold\\x", "C:\\pics")).toBe("C:\\picsold\\x");
});

test("the answer counts the sets and the room the extra copies take", () => {
  expect(foundText([])).toBe("No two files here have the same content.");
  expect(
    foundText([
      { size: 1024, paths: ["a", "b", "c"] },
      { size: 10, paths: ["d", "e"] },
    ]),
  ).toBe(
    "2 sets of files with the same content. The extra copies take 2.01 KB.",
  );
  expect(foundText([{ size: 5, paths: ["a", "b"] }])).toBe(
    "1 set of files with the same content. The extra copy takes 5 bytes.",
  );
});

test("files only in the cloud are said to be left out, never read", () => {
  expect(foundText([], 1)).toBe(
    "No two files here have the same content. 1 file only in the cloud wasn't compared: reading it would download it.",
  );
  expect(foundText([{ size: 5, paths: ["a", "b"] }], 3)).toBe(
    "1 set of files with the same content. The extra copy takes 5 bytes. 3 files only in the cloud weren't compared: reading them would download them.",
  );
});

test("folders only in the cloud are counted apart from files", () => {
  // Review A-M7: a cloud-only folder of 500 files read "1 file only in the cloud".
  expect(foundText([], 0, 1)).toBe(
    "No two files here have the same content. 1 folder only in the cloud wasn't compared: reading it would download it.",
  );
  expect(foundText([], 2, 1)).toBe(
    "No two files here have the same content. 2 files and 1 folder only in the cloud weren't compared: reading them would download them.",
  );
});
