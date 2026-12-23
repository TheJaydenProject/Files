import { expect, test } from "bun:test";
import { fuzzyMatch } from "./fuzzy";

test("no match returns null", () => {
  expect(fuzzyMatch("xyz", "Command palette")).toBeNull();
});

test("word starts outrank mid-word matches", () => {
  const atStarts = fuzzyMatch("nf", "New Folder");
  const midWord = fuzzyMatch("nf", "Info file");
  expect(atStarts).not.toBeNull();
  expect(midWord).not.toBeNull();
  expect(atStarts?.score ?? 0).toBeGreaterThan(midWord?.score ?? 0);
});

test("indices mark the matched characters", () => {
  expect(fuzzyMatch("cp", "Command palette")?.indices).toEqual([0, 8]);
});

test("matching ignores case", () => {
  expect(fuzzyMatch("EXIT", "Exit Files")?.indices).toEqual([0, 1, 2, 3]);
});

test("finds the best alignment, not the first", () => {
  // Greedy would take the "f" right after "n" in "Info"; the word start scores higher.
  expect(fuzzyMatch("nf", "Info file")?.indices).toEqual([1, 5]);
});
