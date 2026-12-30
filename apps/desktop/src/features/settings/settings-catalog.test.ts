import { expect, test } from "bun:test";
import { LINKS_HELP, ROW_WORDS, SECTION_ROWS } from "./settings-catalog";

test("the viewer switch is named for pictures, PDFs and books, and found by its key", () => {
  expect(ROW_WORDS.viewerSwitch[0]).toBe(
    "Open pictures, PDFs and books in Files' viewer",
  );
  expect(ROW_WORDS.viewerSwitch).toContain("pictures.open_in_viewer");
  // It sits in Windows, before the two offers to Windows, named for what they offer.
  const windows = SECTION_ROWS.windows.map((words) => words[0]);
  expect(windows.slice(windows.indexOf(ROW_WORDS.viewerSwitch[0]))).toEqual([
    "Open pictures, PDFs and books in Files' viewer",
    "Offer Files for pictures",
    "Offer Files for PDFs",
    "Restart File Explorer",
  ]);
});

test("Register Files links says what files.book: links open", () => {
  expect(LINKS_HELP).toContain("files.book:");
  expect(LINKS_HELP).toContain("files.viewer:");
  expect(LINKS_HELP).toContain("files.text:");
  expect(ROW_WORDS.links).toContain("files.book");
  expect(ROW_WORDS.links).toContain("files.text");
});
