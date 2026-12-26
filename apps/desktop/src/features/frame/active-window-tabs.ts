import type { WindowTabControls } from "../../commands/window-tab-commands";

let active: WindowTabControls | null = null;

/** The window's tabs set themselves here once loaded; null when they unmount. */
export function setWindowTabControls(controls: WindowTabControls | null): void {
  active = controls;
}

/** Forwards to the window's tabs, so window-tab commands can register at start-up. */
export const windowTabControls: WindowTabControls = {
  newTab: () => active?.newTab(),
  close: (index) => active?.close(index),
  closeOthers: (index) => active?.closeOthers(index),
  next: () => active?.next(),
  previous: () => active?.previous(),
  move: (by, index) => active?.move(by, index),
  toNewWindow: (index) => active?.toNewWindow(index),
  count: () => active?.count() ?? 1,
};
