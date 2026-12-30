import { expect, test } from "bun:test";
import {
  editorKeepsKey,
  editorTitle,
  fileByteToPosition,
  firstMissingLine,
  parseGoTo,
  timestamp,
} from "./editor-model";

test("the big-file view asks for the first line in view not read nor asked for", () => {
  const known = new Set([0, 1, 2, 5]);
  const isKnown = (line: number) => known.has(line);
  expect(firstMissingLine(isKnown, () => false, 0, 8)).toBe(3);
  // Lines 3 and 4 are on their way: the next missing one is 6.
  expect(firstMissingLine(isKnown, (line) => line >= 3 && line < 5, 0, 8)).toBe(
    6,
  );
  expect(
    firstMissingLine(
      () => true,
      () => false,
      0,
      8,
    ),
  ).toBeNull();
  expect(firstMissingLine(isKnown, () => false, 0, 0)).toBeNull();
});

test("the text keeps typing keys; chords and F keys go to the commands", () => {
  const key = (k: string, mods: Partial<KeyboardEvent> = {}) => ({
    key: k,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
    ...mods,
  });
  for (const typed of [
    key("a"),
    key("A", { shiftKey: true }),
    key("Escape"),
    key("Tab"),
    key("Enter"),
    key("ArrowUp"),
  ]) {
    expect(editorKeepsKey(typed)).toBe(true);
  }
  for (const chord of [
    key("s", { ctrlKey: true }),
    key("t", { altKey: true }),
    key("F5"),
    key("F3", { shiftKey: true }),
    key("Tab", { ctrlKey: true }),
  ]) {
    expect(editorKeepsKey(chord)).toBe(false);
  }
});

test("go to parses a line, a percent and @byte", () => {
  expect(parseGoTo("120")).toEqual({ kind: "line", line: 120 });
  expect(parseGoTo(" 50% ")).toEqual({ kind: "percent", percent: 50 });
  expect(parseGoTo("@4096")).toEqual({ kind: "byte", offset: 4096 });
  // Nothing else goes anywhere.
  for (const wrong of ["", "abc", "0", "150%", "@", "@-3", "12.5", "5 lines"]) {
    expect(parseGoTo(wrong)).toBeNull();
  }
});

test("@byte counts the file's own bytes: its encoding, mark and CRLF ends", () => {
  const utf8 = { encoding: "UTF-8", bom: false, crlf: false };
  // "é" is two bytes, so byte 3 is "b"; inside a character, that character; past
  // the end, the end.
  expect(fileByteToPosition("aéb", 3, utf8)).toBe(2);
  expect(fileByteToPosition("aéb", 2, utf8)).toBe(1);
  expect(fileByteToPosition("aéb", 99, utf8)).toBe(3);
  // The 3-byte mark comes first.
  expect(fileByteToPosition("ab", 4, { ...utf8, bom: true })).toBe(1);
  // "a\nb" is "a\r\nb" on disk: byte 3 is "b".
  expect(fileByteToPosition("a\nb", 3, { ...utf8, crlf: true })).toBe(2);
  // UTF-16: two bytes a character after the 2-byte mark.
  expect(
    fileByteToPosition("abcd", 6, {
      encoding: "UTF-16LE",
      bom: true,
      crlf: false,
    }),
  ).toBe(2);
  // One byte a character in a single-byte encoding.
  expect(
    fileByteToPosition("café!", 4, {
      encoding: "windows-1252",
      bom: false,
      crlf: false,
    }),
  ).toBe(4);
});

test("F4's timestamp is the local date and time", () => {
  expect(timestamp(new Date(2026, 11, 29, 8, 5, 9))).toBe(
    "2026-12-29 08:05:09",
  );
});

test("the window is named after the file and its folder", () => {
  expect(editorTitle(String.raw`C:\src\my-repo\notes.md`, false)).toBe(
    "notes.md - my-repo - Files",
  );
  expect(editorTitle(String.raw`C:\src\my-repo\notes.md`, true)).toBe(
    "● notes.md - my-repo - Files",
  );
  expect(editorTitle(null, false)).toBe("Text editor - Files");
});
