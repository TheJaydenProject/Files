/** Rows of cells left to right (thumbnails, tiles, icons), or columns top to bottom (List). */
export type Flow = "rows" | "columns";

export interface GridShape {
  /** Cells in a row (rows) or a column (columns); 1 in the details views. */
  across: number;
  flow: Flow;
}

export type ArrowKey = "left" | "right" | "up" | "down";

/** Where cell `index` sits: its line (a row, or List's column) and its place along it. */
export function cellPlace(
  index: number,
  shape: GridShape,
): { line: number; at: number } {
  const across = Math.max(1, shape.across);
  return { line: Math.floor(index / across), at: index % across };
}

/**
 * The cells to render for a scroll position (DESIGN D-13): every line at least partly on
 * screen, whole, plus `overscan` lines each side. For List, pass the horizontal scroll
 * and the cell turned on its side: its lines are columns.
 */
export function computeGridWindow(
  scrollTop: number,
  viewport: number,
  cell: { w: number; h: number },
  columns: number,
  total: number,
  overscan: number,
): { first: number; count: number } {
  if (total <= 0 || cell.h <= 0) return { first: 0, count: 0 };
  const across = Math.max(1, columns);
  const lines = Math.ceil(total / across);
  const firstLine = Math.max(0, Math.floor(scrollTop / cell.h) - overscan);
  const endLine = Math.min(
    lines,
    Math.ceil((scrollTop + viewport) / cell.h) + overscan,
  );
  const first = Math.min(total, firstLine * across);
  const end = Math.min(total, endLine * across);
  return { first, count: Math.max(0, end - first) };
}

/** How many whole cells fit in `space`; always at least one. */
export function cellsAcross(space: number, cellSize: number): number {
  if (cellSize <= 0) return 1;
  return Math.max(1, Math.floor(space / cellSize));
}

/**
 * Where an arrow key takes the cursor among `total` cells. In rows of cells Left and
 * Right step one cell, carrying on to the next row, and Up and Down one row; in List it's
 * the other way round. In the details views (one cell a row) Left and Right stay put.
 * Never past either end; a step to a line that isn't there stays put, and one into a
 * shorter last line lands on its last cell.
 */
export function gridStep(
  index: number,
  key: ArrowKey,
  shape: GridShape,
  total: number,
): number {
  if (total <= 0) return 0;
  const across = Math.max(1, shape.across);
  const isForward = key === "right" || key === "down";
  const isAlong =
    shape.flow === "rows"
      ? key === "left" || key === "right"
      : key === "up" || key === "down";
  if (isAlong) {
    if (shape.flow === "rows" && across === 1) return index;
    return Math.min(total - 1, Math.max(0, index + (isForward ? 1 : -1)));
  }
  const next = index + (isForward ? across : -across);
  if (next < 0) return index;
  if (next < total) return next;
  const lastLine = Math.floor((total - 1) / across);
  return Math.floor(index / across) < lastLine ? total - 1 : index;
}
