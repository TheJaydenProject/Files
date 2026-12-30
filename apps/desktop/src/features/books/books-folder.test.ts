import { expect, test } from "bun:test";
import { folderToOffer, typedFolder } from "./books-folder";

const isLocal = (address: string) => /^[A-Za-z]:\\/.test(address);

test("a folder pasted from Explorer's Copy as path loses its quotes", () => {
  expect(typedFolder('"D:\\Books\\Novels"')).toBe("D:\\Books\\Novels");
  expect(typedFolder('  "D:\\Books"  ')).toBe("D:\\Books");
  expect(typedFolder("D:\\Books")).toBe("D:\\Books");
  // Nothing typed is Files' own folder.
  expect(typedFolder("   ")).toBeNull();
  expect(typedFolder('""')).toBeNull();
  // A quote that isn't round the whole path stays: Windows refuses it with a reason.
  expect(typedFolder('D:\\Books"')).toBe('D:\\Books"');
});

test("Use the folder shown offers the other pane's folder, else the last one shown", () => {
  const recents = [
    { folder: "C:\\Users\\me\\Music", lastMs: 100 },
    { folder: "\\\\server\\share", lastMs: 300 },
    { folder: "D:\\Books", lastMs: 200 },
  ];
  // The shelf fills the active pane: the other pane's local folder comes first.
  expect(folderToOffer("E:\\Library", recents, isLocal)).toBe("E:\\Library");
  // The other pane shows no local folder: the local folder shown last.
  expect(folderToOffer("books://Books", recents, isLocal)).toBe("D:\\Books");
  expect(folderToOffer(null, recents, isLocal)).toBe("D:\\Books");
  // None at all: nothing to offer.
  expect(folderToOffer(null, [], isLocal)).toBe("");
});
