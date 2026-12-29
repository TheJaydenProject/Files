import { expect, test } from "bun:test";
import {
  archiveFolder,
  archiveParts,
  compressName,
  extractToLabel,
  isArchiveAddress,
  isArchiveName,
  itemsWord,
} from "./archive-model";

test("the names Extract offers itself for are the ones Enter opens as folders", () => {
  for (const name of [
    "a.zip",
    "B.7Z",
    "d.tar",
    "e.tar.gz",
    "f.tgz",
    "h.txz",
    "j.tzst",
    "l.tbz2",
    "m.tbz",
    "m.log.gz",
    "n.xz",
    "o.zst",
    "p.bz2",
  ]) {
    expect(isArchiveName(name)).toBe(true);
  }
  // A .docx or .jar is a zip too, but opens in its own program; RAR isn't read yet.
  for (const name of ["report.docx", "app.jar", "zip", "c.rar", ".zip"]) {
    expect(isArchiveName(name)).toBe(false);
  }
});

test("what is taken out of an archive goes beside it, in the folder it is in", () => {
  expect(archiveFolder(String.raw`zip://C:\x\a.zip|docs\deep`)).toBe(
    String.raw`C:\x`,
  );
  expect(archiveFolder(String.raw`zip://C:\a.zip|`)).toBe("C:\\");
  expect(archiveFolder(String.raw`zip://\\srv\share\a.7z|`)).toBe(
    String.raw`\\srv\share`,
  );
  // Not inside an archive: the folder itself.
  expect(archiveFolder(String.raw`D:\work`)).toBe(String.raw`D:\work`);
});

test("the dialogs say how many items they act on", () => {
  expect(itemsWord(1)).toBe("1 item");
  expect(itemsWord(1234)).toBe("1,234 items");
  expect(extractToLabel(3)).toBe("Extract 3 items to");
  expect(extractToLabel(1)).toBe("Extract 1 item to");
  // Rust couldn't count them: the label still reads.
  expect(extractToLabel(null)).toBe("Extract to");
});

test("a one-click archive is named for the item, without its extension", () => {
  expect(compressName("report.docx", false)).toBe("report");
  expect(compressName("site.tar.gz", false)).toBe("site.tar");
  expect(compressName(".gitignore", false)).toBe(".gitignore");
  expect(compressName("noext", false)).toBe("noext");
  // A folder keeps its whole name, dots and all.
  expect(compressName("v1.2", true)).toBe("v1.2");
});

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
