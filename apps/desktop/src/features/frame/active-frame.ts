import type { FrameControls } from "../../commands/frame-commands";

let active: FrameControls | null = null;

/** The mounted frame sets itself here; null when it unmounts. */
export function setFrameControls(frame: FrameControls | null): void {
  active = frame;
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
  showFileInOtherPane: (folder, name) =>
    active?.showFileInOtherPane(folder, name),
  panePlaces: () => active?.panePlaces() ?? { left: null, right: null },
};
