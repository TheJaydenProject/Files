import { registerCommand } from "./registry";

/** What the archive commands ask of the window. */
export interface ArchiveControls {
  /** The active pane shows a folder inside an archive. */
  isInside(): boolean;
  /** archive.password for that archive, then its folder read again. */
  askPassword(): void;
}

/**
 * Archives as folders (DESIGN Part II "Archives", B-18): inside one, its password can be
 * given again (archive.password), as after giving up when it was asked for.
 */
export function registerArchiveCommands(controls: ArchiveControls): void {
  registerCommand({
    id: "archive.password",
    on: "tab",
    areas: ["main"],
    title: "Archive password…",
    menus: [{ area: "pane", group: "archive", order: 10 }],
    when: () => controls.isInside(),
    run: () => controls.askPassword(),
  });
}
