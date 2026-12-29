import { registerCommand } from "./registry";

/** What the Recycle Bin's commands ask of the window. */
export interface BinControls {
  /** The active pane shows the Recycle Bin. */
  isBin(): boolean;
  /** Puts back what is chosen there, or the item under the cursor. */
  restore(): void;
}

/** The Recycle Bin (B-17): Restore, first in its row menu. */
export function registerBinCommands(controls: BinControls): void {
  registerCommand({
    id: "bin.restore",
    on: "tab",
    areas: ["main"],
    title: "Restore",
    menus: [{ area: "row", group: "bin", order: 0 }],
    when: () => controls.isBin(),
    run: () => controls.restore(),
  });
}
