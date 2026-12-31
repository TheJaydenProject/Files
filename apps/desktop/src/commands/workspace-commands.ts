import { registerCommand } from "./registry";

/** What the workspace dialog does: keep the window tab, or choose one kept. */
export type WorkspaceMode = "save" | "open" | "delete";

export interface WorkspaceControls {
  /** Opens the workspace dialog in `mode`. */
  ask(mode: WorkspaceMode): void;
}

/** Workspaces (B-38): named window-tab layouts, saved and opened again. */
export function registerWorkspaceCommands(controls: WorkspaceControls): void {
  const rows: [string, string, WorkspaceMode][] = [
    ["frame.workspace-save", "Save workspace…", "save"],
    ["frame.workspace-open", "Open workspace…", "open"],
    ["frame.workspace-delete", "Delete workspace…", "delete"],
  ];
  for (const [id, title, mode] of rows) {
    registerCommand({
      id,
      on: "window",
      areas: ["main"],
      title,
      run: () => controls.ask(mode),
    });
  }
}
