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
};
