// The JSON tree draws only the rows in view: a big file's tree can hold tens of
// thousands. Every row's height is known (one line, or a line and a picture box), so
// where each starts is a running sum.

/** Where each row starts, the total height last. */
export function rowOffsets(heights: readonly number[]): number[] {
  const out = [0];
  let y = 0;
  for (const height of heights) {
    y += height;
    out.push(y);
  }
  return out;
}

/** The last row starting at or above `y`. */
function rowAt(offsets: readonly number[], y: number): number {
  let low = 0;
  let high = offsets.length - 2;
  while (low < high) {
    const middle = (low + high + 1) >> 1;
    if ((offsets[middle] ?? 0) <= y) low = middle;
    else high = middle - 1;
  }
  return Math.max(0, low);
}

/**
 * The rows to draw, from `first` up to but not including `last`, for a view scrolled
 * to `top` and `height` tall, with `extra` rows either side.
 */
export function visibleRows(
  offsets: readonly number[],
  top: number,
  height: number,
  extra: number,
): { first: number; last: number } {
  const rows = offsets.length - 1;
  if (rows <= 0) return { first: 0, last: 0 };
  const start = rowAt(offsets, top);
  const end = rowAt(offsets, Math.max(top, top + height - 1));
  return {
    first: Math.max(0, start - extra),
    last: Math.min(rows, end + 1 + extra),
  };
}

/** Where to scroll so row `at` shows whole (its top, if it's taller than the view),
 * moving as little as needed from `top`. */
export function scrollToShow(
  offsets: readonly number[],
  at: number,
  top: number,
  height: number,
): number {
  const start = offsets[at] ?? 0;
  const end = offsets[at + 1] ?? start;
  if (start < top || end - start > height) return start;
  if (end > top + height) return end - height;
  return top;
}
