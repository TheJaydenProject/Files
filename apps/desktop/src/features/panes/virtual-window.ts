/**
 * The rows to render for a scroll position: every row at least partly on screen,
 * plus `overscan` rows each side so a fast scroll doesn't show blank space.
 */
export function computeWindow(
  scrollTop: number,
  viewportHeight: number,
  rowHeight: number,
  totalRows: number,
  overscan: number,
): { first: number; count: number } {
  const firstVisible = Math.floor(scrollTop / rowHeight);
  const endVisible = Math.ceil((scrollTop + viewportHeight) / rowHeight);
  const first = Math.min(totalRows, Math.max(0, firstVisible - overscan));
  const end = Math.min(totalRows, endVisible + overscan);
  return { first, count: Math.max(0, end - first) };
}

/**
 * The rows to render: the window's, and the cursor's wherever it is, so the grid's
 * aria-activedescendant never names a row that isn't there yet (review B-13).
 */
export function rowsToRender(
  first: number,
  count: number,
  cursor: number,
  totalRows: number,
): number[] {
  const rows = Array.from({ length: count }, (_, k) => first + k);
  const isCursorShown = cursor >= first && cursor < first + count;
  if (!isCursorShown && cursor >= 0 && cursor < totalRows) rows.push(cursor);
  return rows;
}
