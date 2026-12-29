import { registerCommand } from "./registry";

/** What the compare commands ask of the window. */
export interface CompareControls {
  /** Both panes show folders on this PC, and different ones. */
  canCompare(): boolean;
  /** The Compare dialog on the two panes' folders; "sync" titles it for syncing. */
  open(mode: "compare" | "sync"): void;
}

/**
 * Compare and sync two panes (DESIGN B-15): one dialog compares the left and right
 * panes' folders and previews every copy a sync would make before it makes any. Beside
 * Find duplicates in the main menu, greyed until both panes show folders on this PC.
 */
export function registerCompareCommands(controls: CompareControls): void {
  const enabled = () => controls.canCompare();
  registerCommand({
    id: "compare.panes",
    on: "window",
    areas: ["main"],
    title: "Compare the two panes…",
    menus: [{ area: "main", group: "sizes", order: 61 }],
    enabled,
    run: () => controls.open("compare"),
  });
  registerCommand({
    id: "compare.sync",
    on: "window",
    areas: ["main"],
    title: "Sync the two panes…",
    menus: [{ area: "main", group: "sizes", order: 62 }],
    enabled,
    run: () => controls.open("sync"),
  });
}
