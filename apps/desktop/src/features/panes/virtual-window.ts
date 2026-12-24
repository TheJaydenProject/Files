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
