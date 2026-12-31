import { expect, test } from "bun:test";
import { asksWithExitQuestions, windowKind } from "./window-kind";

test("a window's kind comes from its label, the one rule main.tsx builds by", () => {
  expect(windowKind("viewer-1")).toBe("viewer");
  expect(windowKind("editor")).toBe("editor");
  expect(windowKind("pdf-2")).toBe("pdf");
  expect(windowKind("book-12")).toBe("book");
  expect(windowKind("link-3")).toBe("link");
  for (const label of ["main", "files-2", "files-17"]) {
    expect(windowKind(label)).toBe("panes");
  }
});

test("every window but a window of panes asks the exit questions with ExitQuestions", () => {
  // Review H5: derived from windowKind, so the two can't drift apart.
  for (const label of ["viewer-1", "editor", "pdf-2", "book-12", "link-3"]) {
    expect(asksWithExitQuestions(label)).toBe(true);
  }
  for (const label of ["main", "files-2", "anything-else"]) {
    expect(asksWithExitQuestions(label)).toBe(false);
    expect(windowKind(label)).toBe("panes");
  }
});
