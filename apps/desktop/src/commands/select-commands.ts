import type { CursorStep } from "./nav-commands";
import { registerCommand } from "./registry";

/** What the selecting keys ask of the active pane (DESIGN Part II). */
export interface SelectControls {
  /**
   * Moves the cursor as the navigating keys do, extending the selection from its anchor
   * ("extend", Shift) or leaving it as it is ("keep", Ctrl).
   */
  moveSelecting(by: CursorStep, how: "extend" | "keep"): void;
  /** Puts the row under the cursor in or out of the selection. */
  toggle(): void;
  all(): void;
  none(): void;
  invert(): void;
}

/** The keys the cursor moves by, with what each moves. */
const STEPS: [key: string, name: string, by: CursorStep][] = [
  ["Up", "up", "up"],
  ["Down", "down", "down"],
  ["Left", "left", "left"],
  ["Right", "right", "right"],
  ["PageUp", "page-up", "pageUp"],
  ["PageDown", "page-down", "pageDown"],
  ["Home", "home", "home"],
  ["End", "end", "end"],
];

/**
 * The selecting keys of the main window ("Main window: selecting and clipboard", and
 * Shift or Ctrl with the navigating keys, Left and Right included for the grid views).
 */
export function registerSelectCommands(select: SelectControls): void {
  const command = (
    id: string,
    title: string,
    keys: string[],
    run: () => void,
  ) => registerCommand({ id, on: "tab", areas: ["main"], title, keys, run });
  command("select.toggle", "Select or unselect", ["Space", "Ctrl+Space"], () =>
    select.toggle(),
  );
  command("select.all", "Select all", ["Ctrl+A"], () => select.all());
  command("select.none", "Select none", ["Ctrl+D"], () => select.none());
  command("select.invert", "Invert the selection", ["Ctrl+Shift+I"], () =>
    select.invert(),
  );
  // Cursor movement stays out of the palette, as the plain keys do.
  for (const [key, name, by] of STEPS) {
    registerCommand({
      id: `select.extend-${name}`,
      on: "tab",
      areas: ["main"],
      title: `Extend the selection ${name.replace("-", " ")}`,
      keys: [`Shift+${key}`],
      run: () => select.moveSelecting(by, "extend"),
      palette: false,
    });
    registerCommand({
      id: `select.keep-${name}`,
      on: "tab",
      areas: ["main"],
      title: `Move ${name.replace("-", " ")}, keeping the selection`,
      keys: [`Ctrl+${key}`],
      run: () => select.moveSelecting(by, "keep"),
      palette: false,
    });
  }
}
