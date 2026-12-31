import type { FrameControls } from "../../commands/frame-commands";

let active: FrameControls | null = null;
/** What waits for a frame: a tab a later launch asked for while the window started. */
let waiting: (() => void)[] = [];
/**
 * How many may wait for a frame: as many as Files keeps for a window (PENDING_MAX), so
 * a script launching `files --run` faster than the window starts can't grow it without
 * end (13A second round, Y8).
 */
export const WAITING_MAX = 32;

/** The mounted frame sets itself here; null when it unmounts. */
export function setFrameControls(frame: FrameControls | null): void {
  active = frame;
  if (frame === null) return;
  const due = waiting;
  waiting = [];
  for (const run of due) run();
}

/**
 * Runs `run` now when a frame is mounted, else as soon as one is; false, leaving it out,
 * when WAITING_MAX already wait.
 */
export function whenFrameMounted(run: () => void): boolean {
  if (active !== null) {
    run();
    return true;
  }
  if (waiting.length >= WAITING_MAX) return false;
  waiting.push(run);
  return true;
}

/** Forwards to the mounted frame, so frame commands can register at start-up. */
export const frameControls: FrameControls = {
  switchPane: () => active?.switchPane(),
  moveSplit: (by) => active?.moveSplit(by),
  resetSplit: () => active?.resetSplit(),
  tabs: (command, target) => active?.tabs(command, target),
  tabPlace: (target) => active?.tabPlace(target) ?? null,
  otherPlace: () => active?.otherPlace() ?? null,
  jumpToTab: (n) => active?.jumpToTab(n),
  canReopenTab: () => active?.canReopenTab() ?? false,
  swapPanes: () => active?.swapPanes(),
  showFolderIn: (pane) => active?.showFolderIn(pane),
  toggleTree: () => active?.toggleTree(),
  moveArea: (by) => active?.moveArea(by),
  openPlace: (place, fromTab, where) =>
    active?.openPlace(place, fromTab, where),
  openTabAt: (folder, name) => active?.openTabAt(folder, name),
  showFileInOtherPane: (folder, name) =>
    active?.showFileInOtherPane(folder, name),
  panePlaces: () => active?.panePlaces() ?? { left: null, right: null },
  currentLayout: () => active?.currentLayout() ?? null,
  restoreLayout: (saved) => active?.restoreLayout(saved),
};
