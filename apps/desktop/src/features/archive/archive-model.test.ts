import { expect, test } from "bun:test";
import { archiveParts, isArchiveAddress } from "./archive-model";

test("an archive's address names the archive and the folder inside", () => {
  expect(archiveParts(String.raw`zip://C:\x\a.zip|docs\deep`)).toEqual({
    file: String.raw`C:\x\a.zip`,
    inner: String.raw`docs\deep`,
  });
  expect(archiveParts(String.raw`ZIP://C:\x\a.zip|`)).toEqual({
    file: String.raw`C:\x\a.zip`,
    inner: "",
  });
  expect(archiveParts(String.raw`C:\x\a.zip`)).toBeNull();
  expect(isArchiveAddress(String.raw`zip://C:\x\a.zip|`)).toBe(true);
  expect(isArchiveAddress("search://2")).toBe(false);
});
