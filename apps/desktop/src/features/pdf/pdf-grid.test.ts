import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import {
  columnsOf,
  fitZoom,
  nextTarget,
  PAGE_GAP,
  rowsOf,
  sizesAtFullScale,
  stageLayout,
  stripPages,
} from "./pdf-grid";

const letter = { width: 816, height: 1056 };
const pages = (n: number) => Array.from({ length: n }, () => letter);

/**
 * The window's stylesheet: pdf.js's wrapped pages made a grid of `--pdf-columns`
 * columns, which lays them out in the rows `rowsOf` gives (the layout the window uses,
 * final review M6).
 */
const css = readFileSync(new URL("./pdf.css", import.meta.url), "utf8");

/** The declarations of the stylesheet's rule for `selector`. */
function ruleOf(selector: string): string {
  const at = css.indexOf(`${selector} {`);
  if (at < 0) throw new Error(`pdf.css has no rule for ${selector}`);
  return css.slice(at, css.indexOf("}", at));
}

const GRID = ".pdf-stage .pdfViewer.scrollWrapped";

test("two_columns_put_two_pages_per_row", () => {
  // The window asks pdf.js for wrapped pages and sets the grid's columns on the stage.
  expect(stageLayout(2, false)).toEqual({
    columns: "2",
    cover: "false",
    style: { "--pdf-columns": 2 },
  });
  // The stylesheet puts that many pages, in order, on each row, a page gap apart...
  expect(ruleOf(GRID)).toContain(
    "grid-template-columns: repeat(var(--pdf-columns), max-content);",
  );
  expect(ruleOf(GRID)).toContain(`gap: ${PAGE_GAP}px;`);
  expect(ruleOf(GRID)).toContain("justify-content: center;");
  // ...which are the rows the keys move between.
  expect(rowsOf(5, 2, false)).toEqual([[1, 2], [3, 4], [5]]);
  expect(nextTarget(2, 2, "Right", 5)).toBe(3);
});

test("cover_alone_starts_page_one_by_itself", () => {
  expect(stageLayout(2, true).cover).toBe("true");
  // The cover's page spans the whole first row, centred; the spreads follow.
  const cover = ruleOf(
    '.pdf-stage[data-cover="true"] .pdfViewer.scrollWrapped .page:first-child',
  );
  expect(cover).toContain("grid-column: 1 / -1;");
  expect(cover).toContain("justify-self: center;");
  expect(rowsOf(5, 2, true)).toEqual([[1], [2, 3], [4, 5]]);
  // One column has no spreads to start: the cover is just the first page.
  expect(stageLayout(1, true).cover).toBe("false");
  expect(rowsOf(3, 1, true)).toEqual([[1], [2], [3]]);
});

test("fit shows a whole row: the widest row and the tallest page fit the viewport", () => {
  const viewport = { width: 1000, height: 900 };
  const zoom = fitZoom(pages(6), 3, false, viewport);
  // Three pages and two gaps across, one page down.
  expect(3 * letter.width * zoom + 2 * PAGE_GAP).toBeLessThanOrEqual(
    viewport.width,
  );
  expect(letter.height * zoom).toBeLessThanOrEqual(viewport.height);
  expect(zoom).toBeCloseTo((1000 - 2 * PAGE_GAP) / (3 * letter.width));
  // A tall window: the row's width is what limits it; a short one, the page's height.
  expect(fitZoom(pages(1), 1, false, { width: 400, height: 2000 })).toBeCloseTo(
    400 / letter.width,
  );
  expect(fitZoom(pages(1), 1, false, { width: 4000, height: 528 })).toBe(0.5);
});

test("page sizes at 100 % come from the views only once pdf.js has a scale", () => {
  const views = [
    { width: 408, height: 528 },
    { width: 528, height: 408 },
  ];
  expect(sizesAtFullScale(views, 0.5)).toEqual([
    letter,
    { width: 1056, height: 816 },
  ]);
  // pdf.js starts with no scale at all (0): there are no sizes to fit yet.
  expect(sizesAtFullScale(views, 0)).toBeNull();
  expect(sizesAtFullScale(views, Number.NaN)).toBeNull();
});

test("the strip shows thirteen pages around the one shown, kept inside the document", () => {
  expect(stripPages(1, 100)).toEqual([1, 13]);
  expect(stripPages(50, 100)).toEqual([44, 56]);
  expect(stripPages(99, 100)).toEqual([88, 100]);
  expect(stripPages(3, 5)).toEqual([1, 5]);
});

test("a hand-edited pdf_columns is read as 1 to 5", () => {
  expect([0, 1, 2.6, 5, 9, Number.NaN].map(columnsOf)).toEqual([
    1, 1, 3, 5, 5, 1,
  ]);
});

test("right_moves_a_row_in_grid_mode", () => {
  // One column: Right and Left are the next and previous page.
  expect(nextTarget(2, 1, "Right", 10)).toBe(3);
  expect(nextTarget(2, 1, "Left", 10)).toBe(1);
  expect(nextTarget(10, 1, "Right", 10)).toBe(10);
  expect(nextTarget(1, 1, "Left", 10)).toBe(1);
  // Three columns: rows are 1-3, 4-6, 7-9, 10; Right goes to the next row's first page.
  expect(nextTarget(2, 3, "Right", 10)).toBe(4);
  expect(nextTarget(5, 3, "Left", 10)).toBe(1);
  expect(nextTarget(8, 3, "PageDown", 10)).toBe(10);
  expect(nextTarget(10, 3, "Right", 10)).toBe(10);
  expect(nextTarget(4, 3, "PageUp", 10)).toBe(1);
  // With the cover alone, rows are 1, 2-4, 5-7, 8-10.
  expect(nextTarget(1, 3, "Right", 10, true)).toBe(2);
  expect(nextTarget(3, 3, "Right", 10, true)).toBe(5);
  expect(nextTarget(6, 3, "Left", 10, true)).toBe(2);
  // Home and End are the first and last page in every layout.
  expect(nextTarget(6, 3, "Home", 10)).toBe(1);
  expect(nextTarget(6, 3, "End", 10)).toBe(10);
});
