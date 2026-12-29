import { registerCommand } from "./registry";

/** What the batch rename commands ask of the window. */
export interface RenameControls {
  /** The active pane has a row chosen, or one under the cursor. */
  canRename(): boolean;
  /** `Ctrl+M`: the rename dialog for what is chosen. */
  open(): void;
  /** A batch rename runs. */
  isRenaming(): boolean;
  /** Stops it: what it renamed so far stays, and undoes as one step. */
  stop(): void;
}

/**
 * Batch rename (DESIGN Part II "File operations"): `Ctrl+M` opens Rename by rules; the
 * main menu holds it beside Undo rename, and "Stop renaming" while a batch runs.
 */
export function registerRenameCommands(controls: RenameControls): void {
  registerCommand({
    id: "rename.rules",
    on: "tab",
    areas: ["main"],
    title: "Rename by rules…",
    keys: ["Ctrl+M"],
    // Part II's main menu: "Rename by rules..., Undo rename" (Undo rename is 140).
    menus: [{ area: "main", group: "rename", order: 139 }],
    enabled: () => controls.canRename(),
    run: () => controls.open(),
  });
  registerCommand({
    id: "rename.stop",
    on: "window",
    areas: ["main"],
    title: "Stop renaming",
    menus: [{ area: "main", group: "rename", order: 141 }],
    when: () => controls.isRenaming(),
    run: () => controls.stop(),
  });
}
