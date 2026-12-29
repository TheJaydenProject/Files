import { expect, test } from "bun:test";
import { iconUrl } from "./icon-url";

const at = "http://files-icon.localhost";

test("a folder and files by their extension", () => {
  expect(iconUrl({ name: "docs", isDir: true }, "C:\\x", 16)).toBe(
    `${at}/folder?size=16`,
  );
  expect(iconUrl({ name: "Report.PDF", isDir: false }, "C:\\x", 16)).toBe(
    `${at}/ext/.pdf?size=16`,
  );
  expect(iconUrl({ name: ".gitignore", isDir: false }, "C:\\x", 24)).toBe(
    `${at}/ext/.gitignore?size=24`,
  );
  expect(iconUrl({ name: "README", isDir: false }, "C:\\x", 16)).toBe(
    `${at}/ext/?size=16`,
  );
  expect(iconUrl({ name: "notes.", isDir: false }, "C:\\x", 16)).toBe(
    `${at}/ext/?size=16`,
  );
});

test("a drive's row in This PC shows the drive's icon", () => {
  const row = { name: "Local Disk (C:)", isDir: true, drive: { letter: "C" } };
  expect(iconUrl(row, "pc://This PC", 16)).toBe(`${at}/drive/C?size=16`);
});

test("programs, icon files and shortcuts show their own icons", () => {
  const own = (name: string, folder: string) =>
    `${at}/path/${encodeURIComponent(`${folder}${folder.endsWith("\\") ? "" : "\\"}${name}`)}?size=32`;
  expect(iconUrl({ name: "tool.EXE", isDir: false }, "C:\\Apps", 32)).toBe(
    own("tool.EXE", "C:\\Apps"),
  );
  expect(iconUrl({ name: "app.lnk", isDir: false }, "C:\\", 32)).toBe(
    own("app.lnk", "C:\\"),
  );
  expect(iconUrl({ name: "logo.ico", isDir: false }, "C:\\x", 32)).toBe(
    own("logo.ico", "C:\\x"),
  );
  // A search result's comes from the folder it was found in.
  const found = { name: "tool.exe", isDir: false, folder: "D:\\Tools" };
  expect(iconUrl(found, "search://1", 32)).toBe(own("tool.exe", "D:\\Tools"));
  // Inside an archive there's no file on disk to ask: its type's icon.
  const packed = { name: "tool.exe", isDir: false, folder: null };
  expect(iconUrl(packed, String.raw`zip://C:\a.zip|bin`, 32)).toBe(
    `${at}/ext/.exe?size=32`,
  );
});
