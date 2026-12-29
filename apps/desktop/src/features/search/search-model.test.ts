import { expect, test } from "bun:test";
import { isSearchAddress, rowPath, splitPath } from "./search-model";

test("a row's file is in the pane's folder, a search result in its own", () => {
  expect(rowPath(String.raw`C:\a`, { name: "x.txt", folder: null })).toBe(
    String.raw`C:\a\x.txt`,
  );
  expect(rowPath("search://2", { name: "x.txt", folder: "D:\\" })).toBe(
    String.raw`D:\x.txt`,
  );
});

test("a search's results are the place search://<id>", () => {
  expect(isSearchAddress("search://3")).toBe(true);
  expect(isSearchAddress("SEARCH://3")).toBe(true);
  expect(isSearchAddress(String.raw`C:\Users`)).toBe(false);
});

test("a result's path splits into the folder it is in and its name", () => {
  expect(splitPath(String.raw`C:\a\b.txt`)).toEqual({
    folder: String.raw`C:\a`,
    name: "b.txt",
  });
  expect(splitPath(String.raw`C:\b.txt`)).toEqual({
    folder: "C:\\",
    name: "b.txt",
  });
  expect(splitPath(String.raw`\\server\share\x`)).toEqual({
    folder: String.raw`\\server\share`,
    name: "x",
  });
  expect(splitPath("C:\\")).toBeNull();
});
