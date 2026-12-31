import type { LayoutDto_Deserialize, LayoutDto_Serialize } from "../bindings";
import { registerCommand } from "./registry";

/** A tab named by its pane and its place in that pane's row. */
export interface TabTarget {
  pane: number;
  index: number;
}

export type TabCommand =
  | "new"
  | "close"
  | "closeOthers"
  | "closeRight"
  | "closeAll"
  | "reopen"
  | "next"
  | "previous"
  | "duplicate"
  | "moveLeft"
  | "moveRight"
  | "moveToOtherPane"
  | "moveToNewWindow";

/** What the window-level keys ask of the frame that holds the panes. */
export interface FrameControls {
  switchPane(): void;
  /** Moves the split by a share of the window; positive widens the left pane. */
  moveSplit(by: number): void;
  resetSplit(): void;
  /** On `target` (the tab whose menu ran it) or else the source pane's shown tab. */
  tabs(command: TabCommand, target?: TabTarget): void;
  /** The folder of `target`, or else of the source pane's shown tab. */
  tabPlace(target?: TabTarget): string | null;
  /** The folder of the pane that isn't the source: F7 and F8 copy and move there. */
  otherPlace(): string | null;
  /** `Ctrl+1` to `Ctrl+9` in the source pane; 9 is the last tab. */
  jumpToTab(n: number): void;
  canReopenTab(): boolean;
  swapPanes(): void;
  /** Opens the source pane's folder in the other, left or right pane. */
  showFolderIn(pane: "other" | "left" | "right"): void;
  /** Shows or hides the folder tree. */
  toggleTree(): void;
  /** Moves the keyboard focus to the next (1) or previous (-1) area: the tree, the
   * left pane, the right pane, left to right and round again. */
  moveArea(by: 1 | -1): void;
  /** Opens `place`, a breadcrumb of tab `fromTab`, in a new tab beside that tab or in
   * the other pane. */
  openPlace(
    place: string,
    fromTab: number,
    where: "newTab" | "otherPane",
  ): void;
  /** `folder` in a new tab beside the source pane's shown tab, and shown, the cursor on
   * `name` when given (`--open-tab`, `--select`, B-37). */
  openTabAt(folder: string, name: string | null): void;
  /** Shows `name` in `folder` in the pane that isn't the source, its cursor on it. */
  showFileInOtherPane(folder: string, name: string): void;
  /** The folders the left and right panes show (Compare names its sides by them). */
  panePlaces(): { left: string | null; right: string | null };
  /** The window tab shown, as Rust keeps layouts (Save workspace…, B-38). */
  currentLayout(): LayoutDto_Deserialize | null;
  /** The window tab shown takes `saved`'s frame and panes (Open workspace…, B-38). */
  restoreLayout(saved: LayoutDto_Serialize): void;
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
  registerCommand({
    id: "frame.toggle-tree",
    on: "window",
    areas: ["main"],
    title: "Show or hide the folder tree",
    keys: ["F9"],
    run: () => frame.toggleTree(),
  });
  // Tab belongs to the panes, so F6 is the keyboard's way into the tree and back.
  registerCommand({
    id: "frame.next-area",
    on: "window",
    areas: ["main"],
    title: "Go to the next area",
    keys: ["F6"],
    run: () => frame.moveArea(1),
  });
  registerCommand({
    id: "frame.previous-area",
    on: "window",
    areas: ["main"],
    title: "Go to the previous area",
    keys: ["Shift+F6"],
    run: () => frame.moveArea(-1),
  });
}
