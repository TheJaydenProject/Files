export interface Point {
  x: number;
  y: number;
}

/** A pane's tab strip as measured on screen, with each tab's left and right edge. */
export interface TabStripRect {
  pane: number;
  left: number;
  top: number;
  right: number;
  bottom: number;
  tabs: readonly { left: number; right: number }[];
}

export type DropTarget = { pane: number; index: number } | "tear-off";

/** Tells the click a drag ends with from a click of its own. */
export interface ClickGuard {
  /** A drag just ended with a drop. */
  arm(): void;
  /** True for the click that drag ended with; that click is then used up. */
  takes(): boolean;
}

/**
 * The browser sends a drag's click in the same task as the release, so the guard lets
 * go once that task ends: a tab dropped on another strip has left the page by then and
 * gets no click, and the next click is a real one (final review M-13).
 */
export function createClickGuard(
  afterThisTask: (fn: () => void) => void = (fn) => setTimeout(fn, 0),
): ClickGuard {
  let isArmed = false;
  return {
    arm: () => {
      isArmed = true;
      afterThisTask(() => {
        isArmed = false;
      });
    },
    takes: () => {
      const was = isArmed;
      isArmed = false;
      return was;
    },
  };
}

/** How far from every strip a dragged tab must go to open in a new window. */
export const TEAR_OFF_DISTANCE = 40;

/**
 * Where a dragged tab lands (DESIGN B-13): the strip under the pointer, or the nearest
 * one within 40 px; farther from every strip, a new window. `index` counts places in
 * that strip's row as it is, before the dragged tab leaves it.
 */
export function dropTarget(
  pointer: Point,
  strips: readonly TabStripRect[],
): DropTarget {
  let nearest: { strip: TabStripRect; distance: number } | null = null;
  for (const strip of strips) {
    const dx = Math.max(strip.left - pointer.x, 0, pointer.x - strip.right);
    const dy = Math.max(strip.top - pointer.y, 0, pointer.y - strip.bottom);
    const distance = Math.hypot(dx, dy);
    if (nearest === null || distance < nearest.distance) {
      nearest = { strip, distance };
    }
  }
  if (nearest === null || nearest.distance > TEAR_OFF_DISTANCE) {
    return "tear-off";
  }
  const index = nearest.strip.tabs.filter(
    (t) => (t.left + t.right) / 2 < pointer.x,
  ).length;
  return { pane: nearest.strip.pane, index };
}
