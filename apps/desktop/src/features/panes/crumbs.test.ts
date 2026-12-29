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

test("a search's results are one crumb that says so", () => {
  expect(crumbs("search://4")).toEqual([
    { label: "Search results", address: "search://4" },
  ]);
});

test("the Recycle Bin is one crumb, named as Explorer names it", () => {
  expect(crumbs("bin://Recycle Bin")).toEqual([
    { label: "Recycle Bin", address: "bin://Recycle Bin" },
  ]);
});

test("an address of another kind stays whole", () => {
  expect(crumbs("")).toEqual([]);
  expect(crumbs("somewhere")).toEqual([
    { label: "somewhere", address: "somewhere" },
  ]);
});
