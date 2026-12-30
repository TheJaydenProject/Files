import { expect, test } from "bun:test";
import {
  childPath,
  flattenTree,
  paneTitle,
  parentRow,
  searchCount,
  stepRow,
} from "./folder-pane-model";

const root = String.raw`C:\src\my-project`;

test("the pane's title is its folder's name in capitals", () => {
  expect(paneTitle(root)).toBe("MY-PROJECT");
  expect(paneTitle("C:\\")).toBe("C:");
  expect(paneTitle(String.raw`\\server\share\docs`)).toBe("DOCS");
});

test("the tree shows open folders' entries under them, a level deeper", () => {
  const entries = new Map([
    [
      root,
      [
        { name: "src", isDir: true },
        { name: "README.md", isDir: false },
      ],
    ],
    [childPath(root, "src"), [{ name: "main.rs", isDir: false }]],
  ]);
  const shut = flattenTree(root, new Set(), entries);
  expect(shut.map((r) => `${r.depth} ${r.name}`)).toEqual([
    "0 src",
    "0 README.md",
  ]);
  const open = flattenTree(root, new Set([childPath(root, "src")]), entries);
  expect(open.map((r) => `${r.depth} ${r.name}`)).toEqual([
    "0 src",
    "1 main.rs",
    "0 README.md",
  ]);
  expect(open[1]?.path).toBe(String.raw`C:\src\my-project\src\main.rs`);
  // An open folder not read yet shows nothing under it until it is.
  expect(
    flattenTree(root, new Set([childPath(root, "src")]), new Map()),
  ).toEqual([]);
});

test("a child's path joins its folder's, a drive root included", () => {
  expect(childPath("C:\\", "Windows")).toBe(String.raw`C:\Windows`);
  expect(childPath(root, "a.txt")).toBe(String.raw`C:\src\my-project\a.txt`);
});

test("the search's count reads as a sentence, one file or many", () => {
  expect(searchCount(1, 500)).toBe("1 file holds it.");
  expect(searchCount(3, 500)).toBe("3 files hold it.");
  expect(searchCount(0, 500)).toBe("No file holds it.");
  expect(searchCount(500, 500)).toBe("The first 500 files that hold it.");
});

test("Left goes from a row to the folder holding it", () => {
  const rows = [
    { path: "a", name: "a", isDir: true, depth: 0 },
    { path: "a\\b", name: "b", isDir: true, depth: 1 },
    { path: "a\\b\\c.txt", name: "c.txt", isDir: false, depth: 2 },
    { path: "a\\d.txt", name: "d.txt", isDir: false, depth: 1 },
  ];
  expect(parentRow(rows, 2)).toBe(1);
  expect(parentRow(rows, 3)).toBe(0);
  // A row of the folder's own level has none.
  expect(parentRow(rows, 0)).toBe(-1);
});

test("the cursor moves within the rows and stays inside them", () => {
  expect(stepRow(0, 3, 1)).toBe(1);
  expect(stepRow(2, 3, 1)).toBe(2);
  expect(stepRow(0, 3, -1)).toBe(0);
  expect(stepRow(-1, 3, 1)).toBe(0);
  expect(stepRow(0, 0, 1)).toBe(-1);
});
