import { registerCommand } from "./registry";

/** What the window-level keys ask of the frame that holds the panes. */
export interface FrameControls {
  switchPane(): void;
  /** Moves the split by a share of the window; positive widens the left pane. */
  moveSplit(by: number): void;
  resetSplit(): void;
}

/** How far "Widen the left/right pane" moves the split. */
export const SPLIT_STEP = 0.05;

/** The frame's keys (DESIGN Part II, "Main window: navigating"). */
export function registerFrameCommands(frame: FrameControls): void {
  registerCommand({
    id: "frame.switch-pane",
    on: "window",
    areas: ["main"],
    title: "Switch the source pane",
    keys: ["Tab"],
    run: () => frame.switchPane(),
  });
  // Tab switches panes, so the splitter is never tabbed to; these keep resizing
  // reachable from the keyboard (through the palette, or keys you bind).
  registerCommand({
    id: "frame.widen-left",
    on: "window",
    areas: ["main"],
    title: "Widen the left pane",
    run: () => frame.moveSplit(SPLIT_STEP),
  });
  registerCommand({
    id: "frame.widen-right",
    on: "window",
    areas: ["main"],
    title: "Widen the right pane",
    run: () => frame.moveSplit(-SPLIT_STEP),
  });
  registerCommand({
    id: "frame.split-equally",
    on: "window",
    areas: ["main"],
    title: "Split the panes equally",
    run: () => frame.resetSplit(),
  });
}
