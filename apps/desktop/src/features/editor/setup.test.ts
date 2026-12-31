import { expect, test } from "bun:test";
import {
  indentLabel,
  indentWidth,
  parseListchars,
  softBackspace,
  softTabSpaces,
  textAttributes,
  wrapsFor,
} from "./setup";

test("the editor's text box has a name, and its scroller something to focus", () => {
  // The fix pass's axe scan of the editor window: CodeMirror's text box had no name,
  // and its scrolling region held nothing axe counts as focusable.
  expect(textAttributes("notes.txt")).toEqual({
    "aria-label": "Text of notes.txt",
    tabindex: "0",
  });
});

test("listchars gives the characters for tabs and trailing spaces", () => {
  expect(parseListchars("tab:→ ,trail:·")).toEqual({ tab: "→", trail: "·" });
  expect(parseListchars("trail:-")).toEqual({ tab: null, trail: "-" });
  expect(parseListchars("")).toEqual({ tab: null, trail: null });
  // vim's escaped comma inside a value is a comma.
  expect(parseListchars("tab:>-,trail:\\,")).toEqual({ tab: ">", trail: "," });
});

test("the indent reads as the status line shows it", () => {
  const four = { expandtab: true, shiftwidth: 4, tabstop: 4 };
  expect(indentLabel(four, null)).toBe("4 spaces");
  expect(indentLabel({ ...four, expandtab: false }, null)).toBe("Tabs");
  // A file's own indent, found when it opened, wins.
  expect(indentLabel(four, "  ")).toBe("2 spaces");
  expect(indentLabel(four, "\t")).toBe("Tabs");
  expect(indentLabel({ ...four, shiftwidth: 1 }, null)).toBe("1 space");
  // vim's shiftwidth=0: an indent is a tabstop wide.
  expect(indentLabel({ ...four, shiftwidth: 0, tabstop: 8 }, null)).toBe(
    "8 spaces",
  );
  expect(indentWidth({ shiftwidth: 0, tabstop: 3 })).toBe(3);
  expect(indentWidth({ shiftwidth: 40, tabstop: 3 })).toBe(16);
});

test("softtabstop: Tab goes to the next stop, Backspace back to the one before", () => {
  expect(softTabSpaces(0, 4)).toBe(4);
  expect(softTabSpaces(2, 4)).toBe(2);
  expect(softTabSpaces(5, 4)).toBe(3);
  expect(softBackspace("    ", 4, 4)).toBe(4);
  expect(softBackspace("      ", 4, 4)).toBe(2);
  // Only spaces go: text before them stays.
  expect(softBackspace("ab  ", 4, 4)).toBe(2);
  expect(softBackspace("abc", 4, 4)).toBe(1);
  // A tab counts as far as its stop: column 5 goes back to 4.
  expect(softBackspace("\t ", 4, 4)).toBe(1);
});

test("Markdown wraps by wrap_prose, every other file by wrap", () => {
  const settings = { wrap: false, wrap_prose: true };
  expect(wrapsFor(settings, "markdown")).toBe(true);
  expect(wrapsFor(settings, "rust")).toBe(false);
  expect(wrapsFor({ wrap: true, wrap_prose: false }, "json")).toBe(true);
});
