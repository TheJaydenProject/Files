import { expect, test } from "bun:test";
import {
  byteKind,
  bytesPerRow,
  nextBookmark,
  offsetText,
  rowHex,
  textCells,
  typedNibble,
} from "./byte-model";

const bytes = (...b: number[]) => new Uint8Array(b);

test("a row's hex is grouped as bytesgroup says, upper or lower case", () => {
  expect(rowHex(bytes(0x41, 0x42, 0x43, 0xff), 2, true)).toEqual([
    "4142",
    "43FF",
  ]);
  expect(rowHex(bytes(0x41, 0xff), 1, false)).toEqual(["41", "ff"]);
});

test("the side column shows each byte in the encoding chosen, one cell a byte", () => {
  expect(textCells(bytes(0x41, 0x00, 0xe9), "ascii")).toEqual(["A", ".", "."]);
  expect(textCells(bytes(0x41, 0x00, 0xe9), "latin1")).toEqual(["A", ".", "é"]);
  expect(textCells(bytes(0x41, 0xc3, 0xa9), "utf8")).toEqual(["A", "é", " "]);
  expect(textCells(bytes(0x41, 0x00, 0x42, 0x00), "utf16le")).toEqual([
    "A",
    " ",
    "B",
    " ",
  ]);
  expect(textCells(bytes(0x00, 0x41), "utf16be")).toEqual(["A", " "]);
});

test("bytes are coloured by kind", () => {
  expect(byteKind(0)).toBe("zero");
  expect(byteKind(0x41)).toBe("text");
  expect(byteKind(0x0a)).toBe("control");
  expect(byteKind(0xe9)).toBe("high");
});

test("offsets read in hex or decimal", () => {
  expect(offsetText(0x1f, false, true)).toBe("0000001F");
  expect(offsetText(0x1f, false, false)).toBe("0000001f");
  expect(offsetText(31, true, true)).toBe("31");
  expect(offsetText(0x1_0000_0000, false, true)).toBe("100000000");
});

test("a typed hex digit sets the byte's high or low half", () => {
  expect(typedNibble(0x00, 0xa, true)).toBe(0xa0);
  expect(typedNibble(0xa0, 0x5, false)).toBe(0xa5);
  expect(typedNibble(0xff, 0x0, true)).toBe(0x0f);
});

test("F2 and Shift+F2 go round the bookmarks", () => {
  expect(nextBookmark([10, 50, 100], 50, true)).toBe(100);
  expect(nextBookmark([10, 50, 100], 50, false)).toBe(10);
  expect(nextBookmark([10, 50, 100], 100, true)).toBe(10);
  expect(nextBookmark([10, 50, 100], 5, false)).toBe(100);
  expect(nextBookmark([], 5, true)).toBeNull();
});

test("bytes a row: the setting, or as many eights as fit", () => {
  expect(bytesPerRow(16, 200)).toBe(16);
  // An offset of 10 characters, then 4 a byte (hex and side column): 24 fit in 120.
  expect(bytesPerRow("fit", 120)).toBe(24);
  expect(bytesPerRow("fit", 20)).toBe(8);
});
