// Notifications (DESIGN Part II keys): Ctrl+Shift+J shows the bell's notes; "Clear
// finished notifications" has no key of its own.

import { registerCommand } from "./registry";

export interface NotesControls {
  /** Shows the notes, newest first. */
  show(): void;
  clearFinished(): void;
  /** There is a finished note to clear. */
  hasFinished(): boolean;
}

export function registerNotesCommands(notes: NotesControls): void {
  registerCommand({
    id: "notes.show",
    on: "window",
    areas: ["main"],
    title: "Notifications",
    keys: ["Ctrl+Shift+J"],
    run: () => notes.show(),
  });
  registerCommand({
    id: "notes.clear-finished",
    on: "window",
    areas: ["main"],
    title: "Clear finished notifications",
    enabled: () => notes.hasFinished(),
    run: () => notes.clearFinished(),
  });
}
