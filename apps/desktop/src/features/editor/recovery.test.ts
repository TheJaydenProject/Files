import { expect, test } from "bun:test";
import type { KeptCopy_Serialize as KeptCopy } from "../../bindings";
import type { Tab } from "./editor-store";
import { recoveryQuestion, restoredTab } from "./recovery";

const kept = (
  copy: string,
  original: string | null,
  name: string,
  more: Partial<KeptCopy> = {},
): KeptCopy => ({
  copy,
  original,
  name,
  encoding: "UTF-8",
  bom: false,
  eol: "Lf",
  stamp: null,
  keptAt: "2026-12-31 18-02-11",
  isGone: false,
  ...more,
});

test("the start-up question lists each copy with the file it came from and when it was kept", () => {
  // Review B-4: the question named only the recovery folder, never the originals; W3:
  // two rounds for one file read the same, with no time.
  const folder = String.raw`C:\Users\me\.files\recovery\2026-12-31 18-02-11`;
  const question = recoveryQuestion([
    kept(`${folder}\\a.txt`, String.raw`C:\one\a.txt`, "a.txt"),
    kept(`${folder}\\a (2).txt`, String.raw`C:\two\a.txt`, "a.txt"),
    kept(`${folder}\\New text.txt`, null, "New text"),
  ]);
  // Review W2: a crashed editor's close keeps its text too, so the question names both.
  expect(question.message).toBe(
    "Files kept unsaved text from its editor when Windows ended a session or an editor window closed after a problem.",
  );
  expect(question.detail).toBe(
    `Files kept a copy of each in ${folder}. Open puts them back in the editor as unsaved changes to the files they came from. Not now asks again the next time Files starts.`,
  );
  expect(question.items).toEqual([
    String.raw`a.txt, from C:\one\a.txt, kept 2026-12-31 18:02`,
    String.raw`a (2).txt, from C:\two\a.txt, kept 2026-12-31 18:02`,
    "New text.txt, a new text never saved, kept 2026-12-31 18:02",
  ]);
  expect(question.confirm).toBe("Open in the editor");
  expect(question.other).toBe("Leave them there");
  expect(question.cancel).toBe("Not now");
});

test("a copy that's gone is named in the question", () => {
  // Review W7: a removal cut short left a list naming a copy that was gone.
  const folder = String.raw`C:\Users\me\.files\recovery\2026-12-30 09-00-00`;
  const question = recoveryQuestion([
    kept(`${folder}\\a.txt`, String.raw`C:\a.txt`, "a.txt", {
      keptAt: "2026-12-30 09-00-00",
      isGone: true,
    }),
  ]);
  expect(question.items).toEqual([
    String.raw`a.txt, from C:\a.txt, kept 2026-12-30 09:00: its copy is gone`,
  ]);
});

test("copies from more than one session's end name the recovery folder; one copy reads as one", () => {
  const root = String.raw`C:\Users\me\.files\recovery`;
  const question = recoveryQuestion([
    kept(`${root}\\2026-12-30 09-00-00\\a.txt`, String.raw`C:\a.txt`, "a.txt"),
    kept(`${root}\\2026-12-31 18-02-11\\b.txt`, String.raw`C:\b.txt`, "b.txt"),
  ]);
  expect(question.detail).toStartWith(`Files kept a copy of each in ${root}. `);
  expect(
    recoveryQuestion([kept(`${root}\\x\\a.txt`, String.raw`C:\a.txt`, "a.txt")])
      .detail,
  ).toBe(
    `Files kept a copy in ${root}\\x. Open puts it back in the editor as unsaved changes to the file it came from. Not now asks again the next time Files starts.`,
  );
});

const fileTab: Tab = {
  id: 7,
  path: String.raw`C:\one\a.txt`,
  name: "a.txt",
  encoding: "UTF-8",
  bom: false,
  eol: "Lf",
  readOnly: false,
  note: null,
  size: 8,
  isBinary: false,
  isText: true,
  isChanged: false,
  cursor: 0,
  totalLines: 0,
  topLine: 0,
  stamp: { size: 8, modifiedMs: 1 },
  formatOn: false,
  bytesOn: false,
  indent: null,
};

test("a kept copy goes back over its own file's tab, written the way the file was", () => {
  // Review B-4: Ctrl+S saved a recovered copy into the recovery folder. W4: the tab
  // takes the stamp the file had when the copy was kept, so a save after the file
  // changed since asks first, as any save does.
  const restore = {
    path: String.raw`C:\one\a.txt`,
    name: "a.txt",
    text: "kept",
    encoding: "windows-1252",
    bom: false,
    eol: "CrLf" as const,
    stamp: { size: 5, modifiedMs: 1_798_718_400_000 },
  };
  expect(restoredTab(restore, fileTab, 9)).toEqual({
    ...fileTab,
    encoding: "windows-1252",
    eol: "CrLf",
    stamp: { size: 5, modifiedMs: 1_798_718_400_000 },
  });
  // A copy kept without a stamp keeps the tab's own.
  expect(restoredTab({ ...restore, stamp: null }, fileTab, 9).stamp).toEqual(
    fileTab.stamp,
  );
});

test("a kept copy whose file is gone, or whose file's tab can't take it, opens as a new text", () => {
  const restore = {
    path: null,
    name: "gone.txt",
    text: "orphan",
    encoding: "UTF-16LE",
    bom: true,
    eol: "CrLf" as const,
    stamp: null,
  };
  expect(restoredTab(restore, undefined, 9)).toMatchObject({
    id: 9,
    path: null,
    name: "gone.txt",
    encoding: "UTF-16LE",
    bom: true,
    eol: "CrLf",
    isText: true,
    readOnly: false,
    stamp: null,
  });
  // A tab with changes of its own keeps them, and one that isn't plain text stays as
  // it is: the copy opens beside it.
  for (const tab of [
    { ...fileTab, isChanged: true },
    { ...fileTab, isText: false },
    { ...fileTab, readOnly: true },
    { ...fileTab, bytesOn: true },
  ]) {
    const beside = restoredTab({ ...restore, path: tab.path }, tab, 9);
    expect(beside.path).toBeNull();
    expect(beside.id).toBe(9);
  }
});
