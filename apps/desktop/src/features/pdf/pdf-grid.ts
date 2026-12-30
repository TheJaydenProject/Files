// Page columns for the PDF reader (DESIGN Part II "PDF and books"): the `1` to `5`
// buttons lay out that many pages per row, and "Cover alone" (`B`) puts page 1 on a row
// of its own so the spreads after it pair up as a printed book's do.

export interface Size {
  width: number;
  height: number;
}

/** A page's place in the grid, in CSS pixels from the grid's top left. */
export interface PageRect {
  /** Counted from 1, as people number pages. */
  page: number;
  row: number;
  column: number;
  x: number;
  y: number;
  width: number;
  height: number;
}

export type Columns = 1 | 2 | 3 | 4 | 5;

/** The space between pages, across and down. */
export const PAGE_GAP = 8;

/** A page asked for that isn't there takes no room. */
const NO_SIZE: Size = { width: 0, height: 0 };

/** `viewer.pdf_columns` as the reader uses it: a hand edit out of range is clamped. */
export function columnsOf(setting: number): Columns {
  if (!Number.isFinite(setting)) return 1;
  return Math.min(5, Math.max(1, Math.round(setting))) as Columns;
}

/** The page numbers on each row: `columns` to a row, the cover alone on the first. */
export function rowsOf(
  pages: number,
  columns: number,
  cover: boolean,
): number[][] {
  const rows: number[][] = [];
  let page = 1;
  // One column has no spreads to start, so the cover is just its first row anyway.
  if (cover && columns > 1 && pages > 0) {
    rows.push([1]);
    page = 2;
  }
  while (page <= pages) {
    const row: number[] = [];
    for (let column = 0; column < columns && page <= pages; column++) {
      row.push(page++);
    }
    rows.push(row);
  }
  return rows;
}

/**
 * Where each page goes: rows of `columns` pages at `zoom` (1 is the sizes given), or
 * "fit", the zoom that shows a whole row (its widest one, and the tallest page) inside
 * `viewport`. Rows are centred across the viewport when narrower than it.
 */
export function gridLayout(
  pageSizes: readonly Size[],
  columns: Columns,
  cover: boolean,
  viewport: Size,
  zoom: number | "fit",
): PageRect[] {
  const rows = rowsOf(pageSizes.length, columns, cover);
  const sizeOf = (page: number) => pageSizes[page - 1] ?? NO_SIZE;
  const rowWidth = (row: readonly number[], scale: number) =>
    row.reduce((sum, page) => sum + sizeOf(page).width * scale, 0) +
    PAGE_GAP * (row.length - 1);
  const scale =
    zoom === "fit"
      ? fitZoom(pageSizes, columns, cover, viewport)
      : Math.max(zoom, 0);
  const widest = Math.max(0, ...rows.map((row) => rowWidth(row, scale)));
  const across = Math.max(viewport.width, widest);
  const rects: PageRect[] = [];
  let y = 0;
  rows.forEach((row, rowIndex) => {
    let x = (across - rowWidth(row, scale)) / 2;
    let tallest = 0;
    row.forEach((page, column) => {
      const { width, height } = sizeOf(page);
      rects.push({
        page,
        row: rowIndex,
        column,
        x,
        y,
        width: width * scale,
        height: height * scale,
      });
      x += width * scale + PAGE_GAP;
      tallest = Math.max(tallest, height * scale);
    });
    y += tallest + PAGE_GAP;
  });
  return rects;
}

/**
 * The pages' sizes at 100 %, from their views' sizes at `scale`; null while pdf.js has
 * no scale yet (it starts at 0), when the views' sizes say nothing.
 */
export function sizesAtFullScale(
  views: readonly Size[],
  scale: number,
): Size[] | null {
  if (!(scale > 0)) return null;
  return views.map((v) => ({
    width: v.width / scale,
    height: v.height / scale,
  }));
}

/** The zoom at which every row fits the viewport across and every page fits it down. */
export function fitZoom(
  pageSizes: readonly Size[],
  columns: Columns,
  cover: boolean,
  viewport: Size,
): number {
  const rows = rowsOf(pageSizes.length, columns, cover);
  const sizeOf = (page: number) => pageSizes[page - 1] ?? NO_SIZE;
  let scale = Number.POSITIVE_INFINITY;
  for (const row of rows) {
    const width = row.reduce((sum, page) => sum + sizeOf(page).width, 0);
    const room = viewport.width - PAGE_GAP * (row.length - 1);
    if (width > 0) scale = Math.min(scale, room / width);
    for (const page of row) {
      const { height } = sizeOf(page);
      if (height > 0) scale = Math.min(scale, viewport.height / height);
    }
  }
  return Number.isFinite(scale) ? Math.max(scale, 0) : 1;
}

/** Pages on each side of the shown one in the thumbnail strip. */
const STRIP_AROUND = 6;

/** The first and last page the strip shows: the shown one's neighbours, kept inside. */
export function stripPages(page: number, pages: number): [number, number] {
  const width = 2 * STRIP_AROUND;
  const last = Math.min(pages, Math.max(page + STRIP_AROUND, width + 1));
  return [Math.max(1, last - width), last];
}

export type MoveKey = "Left" | "Right" | "PageUp" | "PageDown" | "Home" | "End";

/**
 * The page a key goes to from `current`: Left and Right (and PageUp, PageDown) move a
 * page in one column, and a row in the grid, landing on the row's first page; Home and
 * End are the first and last page.
 */
export function nextTarget(
  current: number,
  columns: number,
  key: MoveKey,
  pages: number,
  cover = false,
): number {
  if (pages < 1) return 1;
  if (key === "Home") return 1;
  if (key === "End") return pages;
  const forward = key === "Right" || key === "PageDown";
  if (columns <= 1) {
    return Math.min(pages, Math.max(1, current + (forward ? 1 : -1)));
  }
  const rows = rowsOf(pages, columns, cover);
  const at = Math.max(
    0,
    rows.findIndex((row) => row.includes(current)),
  );
  const to = Math.min(rows.length - 1, Math.max(0, at + (forward ? 1 : -1)));
  return rows[to]?.[0] ?? current;
}
