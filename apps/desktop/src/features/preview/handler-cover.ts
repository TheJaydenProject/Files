/** A box on the page, as getBoundingClientRect gives one. */
export interface Box {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

/**
 * What of Files' can float over a preview panel: menus, dialogs, job cards, notes and
 * tips. Nothing on the page can draw over a handler's window, so it steps aside for them
 * (13A fix X6).
 */
export const FLOATING =
  '.context-menu, [role="menu"], dialog[open], [role="dialog"], .job-cards, .pane-notice, [role="tooltip"]';

/** Whether any of `floating`, laid out at some size, overlaps `area`. */
export function isCovered(area: Box, floating: readonly Box[]): boolean {
  return floating.some(
    (box) =>
      box.right > box.left &&
      box.bottom > box.top &&
      box.left < area.right &&
      area.left < box.right &&
      box.top < area.bottom &&
      area.top < box.bottom,
  );
}

/** Whether a panel has room to show a handler: an empty or hidden one has none (X7). */
export function hasRoom(rect: { width: number; height: number }): boolean {
  return rect.width > 0 && rect.height > 0;
}
