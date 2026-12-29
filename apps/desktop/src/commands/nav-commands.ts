import { type Command, registerCommand } from "./registry";

/**
 * How far a navigating key moves the cursor. The arrows are named: in a grid of cells
 * Up and Down move a row, Left and Right a cell (List the other way round).
 */
export type CursorStep =
  | number
  | "up"
  | "down"
  | "left"
  | "right"
  | "home"
  | "end"
  | "pageUp"
  | "pageDown";

/** What the navigating keys ask of the active pane. */
export interface PaneControls {
  moveCursor(by: CursorStep): void;
  open(): void;
  back(): void;
  forward(): void;
  up(): void;
  refresh(): void;
  editPath(): void;
  /** Opens the folder under the cursor in the other pane or a new tab; a file opens. */
  openElsewhere(where: "otherPane" | "newTab"): void;
}

/**
 * The navigating keys of the main window (DESIGN Part II, "Main window: navigating").
 * Cursor movement stays out of the palette; the rest is offered there too.
 */
export function registerNavCommands(pane: PaneControls): void {
  const nav = (
    id: string,
    title: string,
    keys: string[],
    run: () => void,
    isCursorKey = false,
    menus?: Command["menus"],
  ) =>
    registerCommand({
      id,
      on: "tab",
      areas: ["main"],
      title,
      keys,
      run,
      menus,
      palette: isCursorKey ? false : undefined,
    });
  nav("nav.cursor-up", "Cursor up", ["Up"], () => pane.moveCursor("up"), true);
  nav(
    "nav.cursor-down",
    "Cursor down",
    ["Down"],
    () => pane.moveCursor("down"),
    true,
  );
  nav(
    "nav.cursor-left",
    "Cursor left",
    ["Left"],
    () => pane.moveCursor("left"),
    true,
  );
  nav(
    "nav.cursor-right",
    "Cursor right",
    ["Right"],
    () => pane.moveCursor("right"),
    true,
  );
  nav(
    "nav.page-up",
    "Page up",
    ["PageUp"],
    () => pane.moveCursor("pageUp"),
    true,
  );
  nav(
    "nav.page-down",
    "Page down",
    ["PageDown"],
    () => pane.moveCursor("pageDown"),
    true,
  );
  nav("nav.home", "First item", ["Home"], () => pane.moveCursor("home"), true);
  nav("nav.end", "Last item", ["End"], () => pane.moveCursor("end"), true);
  nav("nav.open", "Open", ["Enter"], () => pane.open(), false, [
    { area: "row", group: "open", order: 10 },
  ]);
  nav("nav.open-other-pane", "Open in the other pane", ["Ctrl+Enter"], () =>
    pane.openElsewhere("otherPane"),
  );
  nav("nav.open-new-tab", "Open in a new tab", ["Shift+Enter"], () =>
    pane.openElsewhere("newTab"),
  );
  nav("nav.back", "Back", ["Alt+Left"], () => pane.back());
  nav("nav.forward", "Forward", ["Alt+Right"], () => pane.forward());
  nav("nav.up", "Up one folder", ["Alt+Up"], () => pane.up());
  nav("nav.refresh", "Refresh", ["F5"], () => pane.refresh());
  nav("nav.edit-path", "Edit the path", ["F4", "Ctrl+L", "Alt+D"], () =>
    pane.editPath(),
  );
}
