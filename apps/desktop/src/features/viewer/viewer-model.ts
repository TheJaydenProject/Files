// Moving through a viewer's folder, and the strip's share of it.

/** The picture Previous, Next, Home or End moves to; previous and next stop at the ends. */
export function pictureAfter(
  index: number,
  count: number,
  to: "previous" | "next" | "first" | "last",
): number {
  const last = Math.max(0, count - 1);
  if (to === "first") return 0;
  if (to === "last") return last;
  const next = index + (to === "next" ? 1 : -1);
  return Math.min(Math.max(next, 0), last);
}

/** How many pictures the strip holds at once. */
const STRIP_COUNT = 25;

/** The strip's pictures, `[from, to)`: centred on the one in front, within the folder. */
export function stripRange(index: number, count: number): [number, number] {
  const shown = Math.min(STRIP_COUNT, count);
  const from = Math.min(
    Math.max(0, index - Math.floor(STRIP_COUNT / 2)),
    count - shown,
  );
  return [from, from + shown];
}
