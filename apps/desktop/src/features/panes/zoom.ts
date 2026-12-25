/** Pane zoom, in percent (Global Constraints: 50 to 300 in steps of 10). */
export const ZOOM_MIN = 50;
export const ZOOM_MAX = 300;
export const ZOOM_STEP = 10;
const ZOOM_NORMAL = 100;

/** Window zoom (`look.scale`): 0.5 to 3.0 in steps of 0.1. */
const SCALE_MIN = 0.5;
const SCALE_MAX = 3;

const clamp = (v: number, min: number, max: number) =>
  Math.min(max, Math.max(min, v));

/**
 * The pane zoom after one step in or out, or back to 100 for 0. A value between steps,
 * from a hand edit, moves to the next step in that direction.
 */
export function zoomStep(current: number, dir: 1 | -1 | 0): number {
  if (dir === 0) return ZOOM_NORMAL;
  const next =
    dir === 1
      ? Math.floor(current / ZOOM_STEP) * ZOOM_STEP + ZOOM_STEP
      : Math.ceil(current / ZOOM_STEP) * ZOOM_STEP - ZOOM_STEP;
  return clamp(next, ZOOM_MIN, ZOOM_MAX);
}

/** The window zoom after one step, rounded to one decimal; back to 1.0 for 0. */
export function scaleStep(current: number, dir: 1 | -1 | 0): number {
  if (dir === 0) return 1;
  return clamp(Math.round(current * 10 + dir) / 10, SCALE_MIN, SCALE_MAX);
}
