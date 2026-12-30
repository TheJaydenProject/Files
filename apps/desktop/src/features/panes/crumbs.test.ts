import { expect, test } from "bun:test";
import { crumbs } from "./crumbs";

test("a local path gives one crumb per folder, each with its whole address", () => {
  expect(crumbs("C:\\Users\\u")).toEqual([
    { label: "C:", address: "C:\\" },
    { label: "Users", address: "C:\\Users" },
    { label: "u", address: "C:\\Users\\u" },
  ]);
});

test("a share's root is one crumb", () => {
  expect(crumbs("\\\\srv\\share\\x")).toEqual([
    { label: "\\\\srv\\share", address: "\\\\srv\\share" },
    { label: "x", address: "\\\\srv\\share\\x" },
  ]);
});

test("a root is a single crumb", () => {
  expect(crumbs("C:\\")).toEqual([{ label: "C:", address: "C:\\" }]);
  expect(crumbs("\\\\srv\\share")).toEqual([
    { label: "\\\\srv\\share", address: "\\\\srv\\share" },
  ]);
});

test("This PC is one crumb, named as Explorer names it", () => {
  expect(crumbs("pc://This PC")).toEqual([
    { label: "This PC", address: "pc://This PC" },
  ]);
});

test("inside an archive, the crumbs go through the archive's folder to the archive", () => {
  expect(crumbs(String.raw`zip://C:\x\a.zip|docs\deep`)).toEqual([
    { label: "C:", address: "C:\\" },
    { label: "x", address: String.raw`C:\x` },
    { label: "a.zip", address: String.raw`zip://C:\x\a.zip|` },
    { label: "docs", address: String.raw`zip://C:\x\a.zip|docs` },
    { label: "deep", address: String.raw`zip://C:\x\a.zip|docs\deep` },
  ]);
  expect(crumbs(String.raw`zip://C:\a.zip|`).map((c) => c.label)).toEqual([
    "C:",
    "a.zip",
  ]);
});

test("a search's results are one crumb that says so", () => {
  expect(crumbs("search://4")).toEqual([
    { label: "Search results", address: "search://4" },
  ]);
});

test("the Recycle Bin is one crumb, named as Explorer names it", () => {
  expect(crumbs("books://Books")).toEqual([
    { label: "Books", address: "books://Books" },
  ]);
  expect(crumbs("bin://Recycle Bin")).toEqual([
    { label: "Recycle Bin", address: "bin://Recycle Bin" },
  ]);
});

test("the Captures are one crumb", () => {
  expect(crumbs("captures://Captures")).toEqual([
    { label: "Captures", address: "captures://Captures" },
  ]);
});

test("an address of another kind stays whole", () => {
  expect(crumbs("")).toEqual([]);
  expect(crumbs("somewhere")).toEqual([
    { label: "somewhere", address: "somewhere" },
  ]);
});
