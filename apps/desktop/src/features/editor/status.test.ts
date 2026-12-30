import { expect, test } from "bun:test";
import {
  blankLines,
  languageOf,
  nextTextSize,
  recordsAt,
  type StatusInput,
  statusText,
  textToSave,
} from "./status";

const base: StatusInput = {
  cursorLine: 1,
  lines: 408,
  sizeBytes: 731_136,
  encoding: "UTF-8",
  eol: "LF",
  indent: "4 spaces",
  language: "json",
};

test("status line matches Part II", () => {
  const text = statusText(base);
  expect(text).toContain("1 / 408 lines");
  expect(text).toContain("714 KB  UTF-8  LF  4 spaces  json");
});

test("one line selected text", () => {
  expect(statusText({ ...base, selectedLines: 1 })).toContain(
    "1 line selected",
  );
  expect(statusText({ ...base, selectedLines: 3 })).toContain(
    "3 lines selected",
  );
  expect(statusText(base)).not.toContain("selected");
});

test("the caret's column and a JSONL file's records show", () => {
  expect(statusText({ ...base, column: 17 })).toContain("Col 17");
  const jsonl = statusText({
    ...base,
    language: "jsonl",
    records: 29,
    cursorRecord: 26,
  });
  expect(jsonl).toContain("[26]");
  expect(jsonl).toContain("29 records  714 KB");
});

test("a JSONL text counts its records, blank lines aside", () => {
  const blanks = blankLines(['{"a":1}', "", '{"b":2}', '{"c":3}', "  "]);
  expect(blanks).toEqual([2, 5]);
  expect(recordsAt(5, blanks, 1)).toEqual({ records: 3, cursorRecord: 0 });
  expect(recordsAt(5, blanks, 4)).toEqual({ records: 3, cursorRecord: 2 });
  // On a blank line the cursor is in no record.
  expect(recordsAt(5, blanks, 2)).toEqual({ records: 3 });
  expect(recordsAt(3, [], 3)).toEqual({ records: 3, cursorRecord: 2 });
});

test("a file's language comes from its name", () => {
  expect(languageOf("data.JSON")).toBe("json");
  expect(languageOf("events.jsonl")).toBe("jsonl");
  expect(languageOf("README.md")).toBe("markdown");
  expect(languageOf("lib.rs")).toBe("rust");
  expect(languageOf("app.tsx")).toBe("tsx");
  expect(languageOf("run.ps1")).toBe("powershell");
  expect(languageOf("notes")).toBe("text");
  expect(languageOf("Makefile")).toBe("makefile");
});

test("saving trims trailing spaces and ends with a line break when set", () => {
  const off = { trimOnSave: false, finalNewline: false };
  expect(textToSave("a  \nb\t", off)).toBe("a  \nb\t");
  expect(textToSave("a  \nb\t", { ...off, trimOnSave: true })).toBe("a\nb");
  expect(textToSave("a\nb", { ...off, finalNewline: true })).toBe("a\nb\n");
  // Already ending in one, or empty: nothing added.
  expect(textToSave("a\n", { ...off, finalNewline: true })).toBe("a\n");
  expect(textToSave("", { ...off, finalNewline: true })).toBe("");
});

test("text size steps between 8 and 32 px, and Ctrl+0 resets to 13", () => {
  expect(nextTextSize(13, "bigger")).toBe(14);
  expect(nextTextSize(32, "bigger")).toBe(32);
  expect(nextTextSize(8, "smaller")).toBe(8);
  expect(nextTextSize(20, "reset")).toBe(13);
});
