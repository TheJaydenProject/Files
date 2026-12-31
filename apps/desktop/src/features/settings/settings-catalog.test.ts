import { expect, test } from "bun:test";
import {
  clampNumber,
  LINK_CHOICES,
  LINKS_HELP,
  NUMBER_RANGES,
  ROW_WORDS,
  rangeWords,
  readTyped,
  SECTION_ROWS,
} from "./settings-catalog";

test("Part II's copying and remote-files settings each have a row", () => {
  const keys = Object.values(ROW_WORDS).map((words) => words[1]);
  for (const key of [
    "copying.links",
    "net.cache",
    "cache.trust_listing_seconds",
    "cache.max_age_days",
    "cache.max_size_gib",
    "cache.min_free_gib",
    "cache.look_seconds",
    "cache.jobs_keep",
  ]) {
    expect(keys).toContain(key);
  }
  expect(SECTION_ROWS.copying).toContain(ROW_WORDS.copyingLinks);
  expect(SECTION_ROWS.remote).toContain(ROW_WORDS.netCache);
});

test("links when copying offers Part II's four choices", () => {
  expect(LINK_CHOICES.map((c) => [c.value, c.label])).toEqual([
    ["ask", "Ask"],
    ["copy", "Copy targets"],
    ["make", "Make links"],
    ["skip", "Skip"],
  ]);
});

test("number settings stay in Part II's ranges", () => {
  expect(NUMBER_RANGES["cache.trust_listing_seconds"]).toEqual({
    min: 0,
    max: 86_400,
  });
  expect(NUMBER_RANGES["cache.look_seconds"]).toEqual({ min: 5, max: 86_400 });
  expect(NUMBER_RANGES["cache.max_age_days"]).toEqual({ min: 0, max: 3650 });
  expect(clampNumber("cache.look_seconds", 1)).toBe(5);
  expect(clampNumber("cache.max_age_days", 9999)).toBe(3650);
  expect(clampNumber("cache.max_size_gib", 12.7)).toBe(12);
  expect(clampNumber("cache.min_free_gib", Number.NaN)).toBe(0);
});

test("Windows' preview handlers are a Folders setting (B-26)", () => {
  expect(ROW_WORDS.previewHandlers).toContain("folders.preview_handlers");
  expect(SECTION_ROWS.folders).toContain(ROW_WORDS.previewHandlers);
});

test("the walk caps are settings in Folders, kept in a range a walk can use (B-34)", () => {
  expect(ROW_WORDS.sizesDepth).toContain("sizes.max_depth");
  expect(ROW_WORDS.sizesEntries).toContain("sizes.max_entries");
  expect(SECTION_ROWS.folders).toContain(ROW_WORDS.sizesDepth);
  expect(SECTION_ROWS.folders).toContain(ROW_WORDS.sizesEntries);
  expect(clampNumber("sizes.max_depth", 0)).toBe(1);
  expect(clampNumber("sizes.max_depth", 500)).toBe(64);
  expect(clampNumber("sizes.max_entries", 10)).toBe(1000);
  // 13A fix X19: at most 5 million, about 1 GB of tree.
  expect(clampNumber("sizes.max_entries", 1e12)).toBe(5_000_000);
});

test("an empty or unreadable box is refused, saying the range (13A fix X27)", () => {
  expect(readTyped("sizes.max_depth", "")).toEqual({
    kind: "refused",
    message: "Type a number from 1 to 64.",
  });
  expect(readTyped("sizes.max_entries", "  ")).toEqual({
    kind: "refused",
    message: "Type a number from 1,000 to 5,000,000.",
  });
  expect(readTyped("sizes.max_entries", "lots")).toEqual({
    kind: "refused",
    message: "Type a number from 1,000 to 5,000,000.",
  });
  expect(readTyped("sizes.max_depth", "100")).toEqual({
    kind: "ok",
    value: 64,
  });
  expect(readTyped("sizes.max_depth", "8")).toEqual({ kind: "ok", value: 8 });
  expect(rangeWords("sizes.max_entries")).toBe("From 1,000 to 5,000,000.");
  expect(rangeWords("no.such")).toBe("");
});

test("every row a section shows is one its search keeps the section for", () => {
  // A search that finds only "WSL" or "OSC 7" must still show the section with the row.
  expect(SECTION_ROWS.window).toContain(ROW_WORDS.treeWsl);
  expect(SECTION_ROWS.terminal).toContain(ROW_WORDS.terminalMarks);
  expect(SECTION_ROWS.remote).toContain(ROW_WORDS.netFind);
  expect(ROW_WORDS.netFind).toContain("net.find");
  // 13A fix X32: the HDR switch is in Captures, found by its key and by "HDR".
  expect(SECTION_ROWS.captures).toContain(ROW_WORDS.captureHdr);
  expect(ROW_WORDS.captureHdr).toContain("captures.hdr_tonemap");
  expect(ROW_WORDS.captureHdr).toContain("HDR");
  // 13A fix X11: Pageant is a setting of its own, found by its key and by name.
  expect(SECTION_ROWS.remote).toContain(ROW_WORDS.netPageant);
  expect(ROW_WORDS.netPageant).toContain("net.pageant");
  expect(ROW_WORDS.netPageant).toContain("Pageant");
});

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
  // Slice 11 registers files.link: with the others.
  expect(LINKS_HELP).toContain("files.link:");
  expect(ROW_WORDS.links).toContain("files.link");
});
