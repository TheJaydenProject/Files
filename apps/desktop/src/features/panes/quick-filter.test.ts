import { expect, test } from "bun:test";
import { applyFilterKey } from "./quick-filter";

test("quick filter keys", () => {
  expect(applyFilterKey("re", "p")).toEqual({ filter: "rep", action: "none" });
  // Space selects instead.
  expect(applyFilterKey("re", " ")).toEqual({ filter: "re", action: "none" });
  expect(applyFilterKey("re", "Backspace")).toEqual({
    filter: "r",
    action: "none",
  });
  expect(applyFilterKey("", "Backspace")).toEqual({ filter: "", action: "up" });
  expect(applyFilterKey("re", "Esc")).toEqual({ filter: "", action: "clear" });
  expect(applyFilterKey("", "Esc")).toEqual({ filter: "", action: "none" });
});

test("Backspace removes a whole emoji", () => {
  expect(applyFilterKey("a😀", "Backspace")).toEqual({
    filter: "a",
    action: "none",
  });
});
