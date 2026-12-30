import type { CaptureStartKind } from "../bindings";
import { registerCommand } from "./registry";

export type CaptureStart = CaptureStartKind;

/** What the capture commands ask of the window. */
export interface CaptureControls {
  /** Asks the capture helper for a capture or a recording. */
  start(kind: CaptureStart): void;
  /** A GIF file is under the active pane's cursor. */
  isGifHere(): boolean;
  /** "Make an MP4 of the GIF": each chosen GIF as an MP4 beside it. */
  makeMp4(): void;
  /** A GIF was recorded since this window opened. */
  hasRecordedGif(): boolean;
  /** "As MP4 instead": the last GIF recorded becomes an MP4; the GIF goes to the bin. */
  asMp4Instead(): void;
  /** An MP4 file is under the active pane's cursor. */
  isMp4Here(): boolean;
  /** "Trim the recording…": the trim dialog (captures.trim) for the MP4 here. */
  trim(): void;
  /** "Make a GIF of the recording…": the GIF dialog (captures.gif) for the MP4 here. */
  makeGif(): void;
  /** "Go to Captures": the active pane shows every capture, newest first. */
  goToCaptures(): void;
  /** The active pane shows the Captures place, with a capture under its cursor. */
  isInCaptures(): boolean;
  /** "Rename and file away…": the file-away dialog (captures.fileAway). */
  fileAway(): void;
  /** "Captures folder…": where captures go (captures.folder). */
  chooseFolder(): void;
}

/**
 * The capture commands (DESIGN FR-16, Part II "Capture hotkeys"): every capture key's
 * action is also a command, in the palette and the pane menu's capture group. The
 * resident helper takes them, so they work with the keys off.
 */
export function registerCaptureCommands(controls: CaptureControls): void {
  // The pane menu sorts every item by its order: the capture group keeps together in a
  // range of its own, after the held items (90) and before select (300).
  const inPane = (n: number) => ({
    area: "pane" as const,
    group: "capture",
    order: 200 + n,
  });
  const capture = (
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
      menus: [inPane(order)],
      run: () => controls.start(kind),
    });
  capture("capture.screen", "Capture the whole screen", "screen", 0);
  capture("capture.window", "Capture the front window", "window", 1);
  capture("capture.region", "Capture a region", "region", 2);
  capture(
    "capture.lastRegion",
    "Capture the last region again",
    "lastRegion",
    3,
  );
  capture("capture.recordMp4", "Record an MP4", "recordMp4", 4);
  capture("capture.recordGif", "Record a GIF", "recordGif", 5);
  capture(
    "capture.recordLastRegionMp4",
    "Record the last region again (MP4)",
    "recordLastRegionMp4",
    6,
  );
  capture(
    "capture.recordLastRegionGif",
    "Record the last region again (GIF)",
    "recordLastRegionGif",
    7,
  );
  capture("capture.recordHere", "Record 1280x720 here", "recordHere", 8);
  registerCommand({
    id: "capture.gifToMp4",
    on: "tab",
    areas: ["main"],
    title: "Make an MP4 of the GIF",
    menus: [inPane(9)],
    when: () => controls.isGifHere(),
    run: () => controls.makeMp4(),
  });
  registerCommand({
    id: "capture.asMp4Instead",
    on: "window",
    areas: ["main"],
    title: "As MP4 instead",
    menus: [inPane(10)],
    enabled: () => controls.hasRecordedGif(),
    run: () => controls.asMp4Instead(),
  });
  registerCommand({
    id: "capture.trim",
    on: "tab",
    areas: ["main"],
    title: "Trim the recording…",
    menus: [inPane(11), { area: "row", group: "capture", order: 0 }],
    when: () => controls.isMp4Here(),
    run: () => controls.trim(),
  });
  // One row item for both directions, worded for the row (Part II's "Make a GIF/MP4 of
  // the recording…"): an MP4 opens the GIF dialog, a GIF makes its MP4 at once.
  registerCommand({
    id: "capture.makeGif",
    on: "tab",
    areas: ["main"],
    title: "Make a GIF/MP4 of the recording…",
    menus: [{ area: "row", group: "capture", order: 1 }],
    menuText: () =>
      controls.isGifHere()
        ? "Make an MP4 of the recording"
        : "Make a GIF of the recording…",
    when: () => controls.isMp4Here() || controls.isGifHere(),
    run: () => (controls.isGifHere() ? controls.makeMp4() : controls.makeGif()),
  });
  registerCommand({
    id: "capture.folder",
    on: "window",
    areas: ["main"],
    title: "Captures folder…",
    menus: [inPane(12)],
    run: () => controls.chooseFolder(),
  });
  // Part II's "Go to Books / Go to Captures" (Ctrl+B / Ctrl+I), a key and a palette
  // command; Part II's main menu has neither. Books is another slice's.
  registerCommand({
    id: "capture.goTo",
    on: "tab",
    areas: ["main"],
    title: "Go to Captures",
    keys: ["Ctrl+I"],
    run: () => controls.goToCaptures(),
  });
  registerCommand({
    id: "capture.fileAway",
    on: "tab",
    areas: ["main"],
    title: "Rename and file away…",
    keys: ["Shift+F2"],
    menus: [{ area: "row", group: "capture", order: 2 }],
    when: () => controls.isInCaptures(),
    run: () => controls.fileAway(),
  });
}
