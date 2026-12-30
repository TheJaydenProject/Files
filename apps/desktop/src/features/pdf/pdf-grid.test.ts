import { expect, test } from "bun:test";
import {
  columnsOf,
  gridLayout,
  nextTarget,
  PAGE_GAP,
  type PageRect,
  rowsOf,
  sizesAtFullScale,
  stripPages,
} from "./pdf-grid";

const letter = { width: 816, height: 1056 };
const pages = (n: number) => Array.from({ length: n }, () => letter);

/** The rect of page `n`, which the layout must have. */
function rectOf(rects: readonly PageRect[], n: number): PageRect {
  const rect = rects.find((r) => r.page === n);
  if (rect === undefined) throw new Error(`no rect for page ${n}`);
  return rect;
}

test("two_columns_put_two_pages_per_row", () => {
  const rects = gridLayout(
    pages(5),
    2,
    false,
    { width: 2000, height: 1200 },
    1,
  );
  expect(rects.map((r) => [r.page, r.row, r.column])).toEqual([
    [1, 0, 0],
    [2, 0, 1],
    [3, 1, 0],
    [4, 1, 1],
    [5, 2, 0],
  ]);
  const [one, two, three] = [1, 2, 3].map((n) => rectOf(rects, n));
  // Side by side on one row, the next row below it.
  expect(two?.y).toBe(one?.y);
  expect(two?.x).toBe((one?.x ?? 0) + letter.width + PAGE_GAP);
  expect(three?.y).toBe((one?.y ?? 0) + letter.height + PAGE_GAP);
  // A row is centred in a viewport wider than it.
  const rowWidth = 2 * letter.width + PAGE_GAP;
  expect(one?.x).toBe((2000 - rowWidth) / 2);
});

test("cover_alone_starts_page_one_by_itself", () => {
  expect(rowsOf(5, 2, true)).toEqual([[1], [2, 3], [4, 5]]);
  const rects = gridLayout(pages(5), 2, true, { width: 2000, height: 1200 }, 1);
  expect(rects.map((r) => [r.page, r.row, r.column])).toEqual([
    [1, 0, 0],
    [2, 1, 0],
    [3, 1, 1],
    [4, 2, 0],
    [5, 2, 1],
  ]);
  // The cover is centred on its own row; the spreads start on the row below.
  const cover = rectOf(rects, 1);
  expect(cover.x).toBe((2000 - letter.width) / 2);
  expect(rectOf(rects, 2).y).toBe(cover.y + letter.height + PAGE_GAP);
  // One column has no spreads to start: the cover is just the first page.
  expect(rowsOf(3, 1, true)).toEqual([[1], [2], [3]]);
});

test("fit shows a whole row: the widest row and the tallest page fit the viewport", () => {
  const viewport = { width: 1000, height: 900 };
  const rects = gridLayout(pages(6), 3, false, viewport, "fit");
  const right = Math.max(...rects.map((r) => r.x + r.width));
  const left = Math.min(...rects.map((r) => r.x));
  expect(left).toBeGreaterThanOrEqual(0);
  expect(right).toBeLessThanOrEqual(viewport.width);
  expect(rectOf(rects, 1).height).toBeLessThanOrEqual(viewport.height);
  // A number is a plain zoom: 50 % halves every page.
  const half = gridLayout(pages(2), 1, false, viewport, 0.5);
  expect(rectOf(half, 1).width).toBe(letter.width / 2);
  expect(rectOf(half, 2).y).toBe(
    rectOf(half, 1).y + letter.height / 2 + PAGE_GAP,
  );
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
