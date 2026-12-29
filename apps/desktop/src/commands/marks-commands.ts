import { registerCommand } from "./registry";

/** What "Select the marked files" asks of the window. */
export interface MarksControls {
  showsLocalFolder(): boolean;
  /** Chooses the rows the viewer marked in the pane's folder. */
  selectMarked(): void;
}

/**
 * "Select the marked files" (DESIGN: marks are kept per folder for the session, and
 * the pane chooses them): the pictures marked with Space in the viewer.
 */
export function registerMarksCommands(controls: MarksControls): void {
  registerCommand({
    id: "marks.select",
    on: "tab",
    areas: ["main"],
    title: "Select the marked files",
    menus: [{ area: "pane", group: "select", order: 300 }],
    when: () => controls.showsLocalFolder(),
    run: () => controls.selectMarked(),
  });
}
