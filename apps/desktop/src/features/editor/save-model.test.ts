import { expect, test } from "bun:test";
import { ChangeSet, Text } from "@codemirror/state";
import {
  afterSave,
  encodingChoice,
  needsWrite,
  saveChanges,
  saveRefusal,
  saveRequest,
  serialQueue,
  unsavedTexts,
} from "./save-model";
import { textToSave } from "./status";

const doc = (text: string) => Text.of(text.split("\n"));
const rules = { trimOnSave: true, finalNewline: true };

test("the save's trims are changes that give what textToSave writes", () => {
  for (const text of ["a  \nb\t", "a\n  ", "", "x", "a \r\nb  ", "done\n"]) {
    const before = doc(text);
    expect(saveChanges(before, rules).apply(before).toString()).toBe(
      textToSave(text, rules),
    );
  }
  const before = doc("a  ");
  expect(
    saveChanges(before, { trimOnSave: false, finalNewline: false }).empty,
  ).toBe(true);
});

test("typing during a save survives its trims, and the tab stays unsaved", () => {
  const before = doc("a  \nb");
  const trim = saveChanges(before, { trimOnSave: true, finalNewline: false });
  // Nothing typed meanwhile: the tab shows the file and is saved.
  const calm = afterSave(before, trim, ChangeSet.empty(before.length));
  expect(calm.apply.apply(before).toString()).toBe("a\nb");
  expect(calm.file.toString()).toBe("a\nb");
  // "X" typed at the end and "Z" between the two spaces while the save ran.
  const typed = ChangeSet.of(
    [
      { from: 2, insert: "Z" },
      { from: 5, insert: "X" },
    ],
    before.length,
  );
  const now = typed.apply(before);
  const busy = afterSave(before, trim, typed);
  expect(busy.apply.apply(now).toString()).toBe("aZ\nbX");
  expect(busy.file.toString()).toBe("a\nb");
});

test("a read-only file isn't saved over itself, nor onto a file another tab holds", () => {
  const tab = {
    id: 1,
    path: String.raw`C:\a.txt`,
    readOnly: true,
    bytesOn: false,
    note: "Opened read-only: bad bytes.",
  };
  const tabs = [tab, { id: 2, path: String.raw`C:\b.txt` }];
  expect(saveRefusal(tab, String.raw`C:\a.txt`, tabs)).toBe(
    "Opened read-only: bad bytes.",
  );
  expect(saveRefusal(tab, String.raw`C:\c.txt`, tabs)).toBeNull();
  expect(
    saveRefusal({ ...tab, readOnly: false }, String.raw`c:\B.TXT`, tabs),
  ).toBe(
    "“b.txt” is open in another tab: save it there, or close that tab first.",
  );
  // The byte view edits files the text couldn't: its own file is fine.
  expect(
    saveRefusal({ ...tab, bytesOn: true }, String.raw`C:\a.txt`, tabs),
  ).toBeNull();
});

test("an unchanged text is never written again over its own file", () => {
  const tab = {
    path: String.raw`C:\a.txt`,
    isChanged: false,
    encoding: "Shift_JIS",
    bom: false,
  };
  expect(needsWrite(tab, String.raw`c:\A.TXT`)).toBe(false);
  expect(needsWrite({ ...tab, isChanged: true }, String.raw`C:\a.txt`)).toBe(
    true,
  );
  // Save as writes the new file; a new encoding writes the file in it.
  expect(needsWrite(tab, String.raw`C:\b.txt`)).toBe(true);
  expect(
    needsWrite(tab, String.raw`C:\a.txt`, { encoding: "UTF-8", bom: false }),
  ).toBe(true);
  expect(
    needsWrite(tab, String.raw`C:\a.txt`, {
      encoding: "Shift_JIS",
      bom: false,
    }),
  ).toBe(false);
  expect(needsWrite({ ...tab, path: null }, String.raw`C:\a.txt`)).toBe(true);
});

test("a save carries the file as read, and asks before replacing another", () => {
  const stamp = { size: 3, modifiedMs: 100 };
  const tab = { path: String.raw`C:\a.txt`, stamp };
  // Its own file: Rust compares it with the file as it is now.
  expect(saveRequest(tab, String.raw`c:\A.TXT`)).toEqual({
    expected: stamp,
    replace: true,
  });
  // Overwrite chosen: nothing to compare with.
  expect(saveRequest(tab, String.raw`C:\a.txt`, "overwrite")).toEqual({
    expected: null,
    replace: true,
  });
  // Save as onto another name: a file there waits for Replace.
  expect(saveRequest(tab, String.raw`C:\b.txt`)).toEqual({
    expected: null,
    replace: false,
  });
  expect(saveRequest(tab, String.raw`C:\b.txt`, "replace")).toEqual({
    expected: null,
    replace: true,
  });
  expect(
    saveRequest({ path: null, stamp: null }, String.raw`C:\new.txt`),
  ).toEqual({ expected: null, replace: false });
});

test("Save with encoding takes the names people write", () => {
  expect(encodingChoice("utf8")).toEqual({ encoding: "UTF-8", bom: false });
  expect(encodingChoice(" UTF-8 with BOM ")).toEqual({
    encoding: "UTF-8",
    bom: true,
  });
  expect(encodingChoice("UTF-16 LE")).toEqual({
    encoding: "UTF-16LE",
    bom: true,
  });
  expect(encodingChoice("utf-16be")).toEqual({
    encoding: "UTF-16BE",
    bom: true,
  });
  // Any other name goes to Rust, which knows every encoding's labels.
  expect(encodingChoice("windows-1252")).toEqual({
    encoding: "windows-1252",
    bom: false,
  });
  expect(encodingChoice("  ")).toBeNull();
});

test("Rust keeps the text of changed text tabs only, for a Windows restart", () => {
  const base = {
    path: String.raw`C:\a.txt`,
    name: "a.txt",
    isChanged: true,
    isText: true,
    bytesOn: false,
  };
  const tabs = [
    { ...base, id: 1 },
    { ...base, id: 2, isChanged: false, path: String.raw`C:\b.txt` },
    // The byte view's edits live in Rust; a file too big to edit has no text here.
    { ...base, id: 3, bytesOn: true },
    { ...base, id: 4, isText: false },
    { ...base, id: 5, path: null, name: "New text" },
    { ...base, id: 6, name: "big.log" },
  ];
  const texts = new Map([
    [1, doc("one")],
    [2, doc("two")],
    [3, doc("three")],
    [5, doc("five")],
    [6, doc("x".repeat(11))],
  ]);
  expect(unsavedTexts(tabs, (t) => texts.get(t.id), 10)).toEqual([
    { path: String.raw`C:\a.txt`, name: "a.txt", text: "one" },
    { path: null, name: "New text", text: "five" },
  ]);
});

test("saves of one tab run one after another", async () => {
  const run = serialQueue();
  const order: string[] = [];
  let release = () => {};
  const first = run(1, async () => {
    order.push("first starts");
    await new Promise<void>((done) => {
      release = done;
    });
    order.push("first ends");
    return true;
  });
  const second = run(1, async () => {
    order.push("second starts");
    return true;
  });
  const other = run(2, async () => {
    order.push("other tab");
    return true;
  });
  await other;
  expect(order).toEqual(["first starts", "other tab"]);
  release();
  expect(await first).toBe(true);
  expect(await second).toBe(true);
  expect(order).toEqual([
    "first starts",
    "other tab",
    "first ends",
    "second starts",
  ]);
});
