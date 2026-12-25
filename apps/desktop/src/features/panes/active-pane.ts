import type { PaneControls } from "../../commands/nav-commands";

/** What the active pane offers to keys; the pane sets it while it is mounted. */
export interface ActivePane extends PaneControls {
  /** A key the dispatcher didn't use, for the quick filter; true when it was used. */
  filterKey(key: string): boolean;
}

let active: ActivePane | null = null;

export function setActivePane(pane: ActivePane | null): void {
  active = pane;
}

export function activePane(): ActivePane | null {
  return active;
}

/**
 * Forwards to whichever pane is active, so the navigation commands can be registered
 * at start-up, before any pane exists.
 */
export const paneControls: PaneControls = {
  moveCursor: (by) => active?.moveCursor(by),
  open: () => active?.open(),
  back: () => active?.back(),
  forward: () => active?.forward(),
  up: () => active?.up(),
  refresh: () => active?.refresh(),
  editPath: () => active?.editPath(),
};
