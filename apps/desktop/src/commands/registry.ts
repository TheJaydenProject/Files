// The command registry (DESIGN 7.10): menus, toolbars, the palette, keys and the
// shortcuts page all come from this one list.

export type Area =
  | "main"
  /** The Settings window over the main window, Keyboard shortcuts page included. */
  | "settings"
  | "viewer"
  | "pdf"
  | "book"
  | "editor"
  | "bytes"
  | "jsontree"
  | "search"
  | "link"
  | "capture";

export type MenuArea =
  | "main"
  | "pane"
  | "row"
  | "tab"
  /** A window tab in the titlebar. */
  | "windowTab"
  | "crumb"
  | "archive"
  | "folder"
  | "tree"
  | "view"
  | "sort"
  | "group"
  /** The column titles' right-click menu. */
  | "header"
  /** Its Columns submenu: a toggle per column, grouped by subject. */
  | "columns";

/** What a command sees when it runs or decides how to show itself. Later slices add the pane, selection and clipboard. */
export interface Ctx {
  area: Area;
}

/** Icon names arrive with the icon set; any name until then. */
export type IconName = string;

export interface Command {
  id: string; // "ops.duplicate": stable, never reused for something else
  on: "window" | "tab"; // what it acts on
  areas: Area[]; // where its keys work
  title: string | ((c: Ctx) => string);
  short?: string; // compact button label, e.g. "Prop."
  icon?: IconName;
  keys?: string[]; // factory keys, grammar in DESIGN 7.6
  menus?: { area: MenuArea; group: string; order: number }[];
  bar?: number; // toolbar slot
  barKept?: boolean; // stays when File buttons are off
  menuText?: (c: Ctx) => string; // dynamic label, e.g. Compress to "name.zip"
  submenu?: MenuArea; // choosing it in a menu opens this menu there instead
  when?: (c: Ctx) => boolean; // false: hidden
  enabled?: (c: Ctx) => boolean; // false: shown greyed
  why?: (c: Ctx) => string | undefined; // why it's greyed, said on its menu item
  lit?: (c: Ctx) => boolean | string; // toggle state or live status text
  inFields?: boolean; // works while typing
  everywhere?: boolean; // offered from any window
  palette?: boolean; // false: keys and menus only, not offered in the palette
  run: (c: Ctx, args?: unknown) => void | Promise<void>;
}

const registry = new Map<string, Command>();

/** Adds a command; an id may be registered only once. */
export function registerCommand(cmd: Command): void {
  if (registry.has(cmd.id)) {
    throw new Error(`The command "${cmd.id}" is registered twice.`);
  }
  registry.set(cmd.id, cmd);
}

/** Takes a command out, as a settings change does for the ones made from settings. */
export function unregisterCommand(id: string): void {
  registry.delete(id);
}

export function getCommand(id: string): Command | undefined {
  return registry.get(id);
}

/** Every command, in the order it was registered. */
export function listCommands(): readonly Command[] {
  return [...registry.values()];
}

export function resetRegistryForTests(): void {
  registry.clear();
}

/** A command's title in this context. */
export function titleOf(cmd: Command, ctx: Ctx): string {
  return typeof cmd.title === "string" ? cmd.title : cmd.title(ctx);
}
