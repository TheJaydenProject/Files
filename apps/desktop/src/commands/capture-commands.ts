import type { CaptureStartKind } from "../bindings";
import { registerCommand } from "./registry";

export type CaptureStart = CaptureStartKind;

/** What the capture commands ask of the window. */
export interface CaptureControls {
  /** Asks the capture helper for a still. */
  start(kind: CaptureStart): void;
}

/**
 * The capture commands (DESIGN FR-16, Part II "Capture hotkeys"): every capture key's
 * action is also a command, in the palette and the pane menu's capture group. The
 * resident helper takes them, so they work with the keys off.
 */
export function registerCaptureCommands(controls: CaptureControls): void {
  const still = (
    id: string,
    title: string,
    kind: CaptureStart,
    order: number,
  ) =>
    registerCommand({
      id,
      on: "window",
      areas: ["main"],
      title,
      menus: [{ area: "pane", group: "capture", order }],
      run: () => controls.start(kind),
    });
  still("capture.screen", "Capture the whole screen", "screen", 0);
  still("capture.window", "Capture the front window", "window", 1);
  still("capture.region", "Capture a region", "region", 2);
  still("capture.lastRegion", "Capture the last region again", "lastRegion", 3);
  still("capture.recordMp4", "Record an MP4", "recordMp4", 4);
  still(
    "capture.recordLastRegionMp4",
    "Record the last region again (MP4)",
    "recordLastRegionMp4",
    5,
  );
  still("capture.recordHere", "Record 1280x720 here", "recordHere", 6);
}
